use tmf_fx::curve::{ColorGradient, Envelope};
use tmf_fx::model::*;
use tmf_fx::{EmitParams, FxCamera, ParticleModel, ParticleSystem};

fn smoke_type() -> ParticleType {
    ParticleType {
        name: Some("Smoke".into()),
        material: None,
        material_path: None,
        kind: ParticleKind::Standard,
        standard_render_mode: StandardRenderMode::QuadCamera,
        multi_state_render_mode: MultiStateRenderMode::LineNormal,
        ratio_xy: 1.0,
        ref_pos: [0.0, -1.0],
        pitch: 0.0,
        pitch_variation: 0.0,
        yaw: 0.0,
        yaw_variation: 30.0,
        roll: 0.0,
        roll_variation: 0.0,
        color_gradient: ColorGradient::WHITE,
        gradient_use: GradientUse::RandomConstantColor,
        color_modulate_with_transparency: false,
        color_use_intensity: false,
        max_particle_count: 200,
        birth_step: BirthStep::FixedDist,
        birth_period: 0.05,
        birth_min_dist: 0.2,
        birth_pos_type: BirthPos::Fixed,
        birth_pos: [0.0; 3],
        life: 2.0,
        life_variation: 1.0,
        size: 1.0,
        size_variation: 0.5,
        size_use_intensity: true,
        size_use_emission_zone: false,
        size_emission_zone_scale: 1.0,
        size_over_life: Envelope {
            values: [0.0, 0.5, 2.0, 2.0],
            pos1: 0.0,
            pos2: 1.0,
            ..Envelope::ONE
        },
        size_use_size_x: false,
        size_x_over_life: Envelope::ONE,
        size_speed_scale: 1.0,
        velocity: 1.0,
        velocity_variation: 0.0,
        weight: 1.0,
        weight_variation: 0.0,
        roll_speed: 0.0,
        roll_speed_variation: 0.5,
        transparency: 1.0,
        transparency_variation: 0.0,
        transparency_use_intensity: true,
        transparency_over_life: Envelope {
            values: [1.0, 1.0, 1.0, 0.0],
            ..Envelope::ONE
        },
        fluid_friction: 3.0,
        fluid_friction_variation: 0.1,
        fluid_friction_use_intensity: false,
        fluid_friction_intensity_base: 0.0,
        intensity_filter: Envelope {
            values: [0.0, 0.2, 0.8, 1.0],
            ..Envelope::ONE
        },
        atlas: Atlas::None,
        atlas_dim: [1, 1],
        atlas_fixed_index: 0,
        u_scale_dist: 1.0,
        v_scale_dist: 1.0,
        view_dist2_max: 1e7,
        sort_sprites: false,
        splash: Splash::default(),
        use_game_timer: true,
    }
}

fn marks_type() -> ParticleType {
    ParticleType {
        kind: ParticleKind::MultiState,
        multi_state_render_mode: MultiStateRenderMode::QuadCenterLeft,
        birth_step: BirthStep::MinDist,
        birth_min_dist: 1.0,
        life: 100_000.0,
        life_variation: 0.0,
        size: 0.2,
        size_variation: 0.0,
        velocity: 0.0,
        weight: 0.0,
        ref_pos: [0.0, 0.0],
        size_over_life: Envelope::ONE,
        transparency_over_life: Envelope::ONE,
        transparency_use_intensity: false,
        max_particle_count: 800,
        ..smoke_type()
    }
}

fn model(types: Vec<ParticleType>) -> ParticleModel {
    ParticleModel {
        path: "Test.ParticleModel.Gbx".into(),
        types,
    }
}

/// Drives an emitter along +X at 20 m/s for one second, active between 0.2 s and 0.8 s.
fn run(sys: &mut ParticleSystem, id: tmf_fx::EmitterId) {
    run_from(sys, id, 0);
}

fn run_from(sys: &mut ParticleSystem, id: tmf_fx::EmitterId, start_ms: i64) {
    for tick in 0..=100i64 {
        let t = tick as f32 / 100.0;
        let p = EmitParams {
            pos: [20.0 * t, 0.0, 0.0],
            ..EmitParams::default()
        };
        sys.set_emitter(id, (0.2..0.8).contains(&t), p);
        sys.update(start_ms + tick * 10);
    }
}

fn camera() -> FxCamera {
    FxCamera::looking([10.0, 5.0, -15.0], [0.0, -0.3, 1.0])
}

#[test]
fn same_input_same_particles() {
    let m = model(vec![smoke_type(), marks_type()]);
    let frames: Vec<_> = (0..2)
        .map(|_| {
            let mut s = ParticleSystem::new(42);
            let id = s.add_emitter(&m, &[]);
            run(&mut s, id);
            s.frame(1003.0, &camera())
        })
        .collect();
    assert!(frames[0].billboard_count() > 20);
    assert!(frames[0].ribbon_segment_count() > 5);
    assert_eq!(frames[0].billboards[0].billboards, frames[1].billboards[0].billboards);
    assert_eq!(frames[0].ribbons[0].vertices, frames[1].ribbons[0].vertices);
}

#[test]
fn fixed_dist_spacing_and_marks() {
    let m = model(vec![smoke_type(), marks_type()]);
    let mut s = ParticleSystem::new(1);
    let id = s.add_emitter(&m, &[]);
    run(&mut s, id);
    let f = s.frame(1000.0, &camera());
    // 0.6 s at 20 m/s = 12 m: smoke every 0.2 m → about 60 puffs (some may have died: life ≥ 1 s).
    let n = f.billboard_count();
    assert!((50..=62).contains(&n), "{n} puffs");
    // Marks: one particle per metre once moved more than 1 m → about 11 segments, all flat.
    let r = &f.ribbons[0];
    assert!((9..=12).contains(&(r.vertices.len() / 6)), "{} segments", r.vertices.len() / 6);
    assert!(r.vertices.iter().all(|v| v.position[1].abs() < 1e-5));
    // Strip is 0.4 m wide across the emitter x axis... which is the direction of travel here,
    // so check the v coordinate grows along the strip instead.
    let vmax = r.vertices.iter().map(|v| v.uv[1]).fold(0.0f32, f32::max);
    assert!(vmax > 8.0, "{vmax}");
}

#[test]
fn frame_rate_independent_evaluation() {
    // Updating at the physics tick and rendering at odd frame times must give the same picture
    // for the same render time, whatever frames were drawn before.
    let m = model(vec![smoke_type()]);
    let mut a = ParticleSystem::new(9);
    let ia = a.add_emitter(&m, &[]);
    run(&mut a, ia);
    let mut b = ParticleSystem::new(9);
    let ib = b.add_emitter(&m, &[]);
    for tick in 0..=100i64 {
        let t = tick as f32 / 100.0;
        b.set_emitter(
            ib,
            (0.2..0.8).contains(&t),
            EmitParams {
                pos: [20.0 * t, 0.0, 0.0],
                ..EmitParams::default()
            },
        );
        b.update(tick * 10);
        let _ = b.frame(tick as f64 * 10.0 + 3.7, &camera());
    }
    let fa = a.frame(1001.5, &camera());
    let fb = b.frame(1001.5, &camera());
    assert_eq!(fa.billboards[0].billboards, fb.billboards[0].billboards);
}

#[test]
fn culling_only_drops_what_is_behind() {
    let m = model(vec![smoke_type(), marks_type()]);
    let mut s = ParticleSystem::new(11);
    let id = s.add_emitter(&m, &[]);
    run(&mut s, id);
    let count = |cam: FxCamera| {
        let f = s.frame(1001.0, &cam);
        (f.billboard_count(), f.ribbon_segment_count())
    };
    // The trail runs from x = 4 to x = 16 m: seen from far away everything is in front.
    let all = count(FxCamera::looking([-50.0, 2.0, 0.0], [1.0, 0.0, 0.0]));
    assert!(all.0 > 20 && all.1 > 5, "{all:?}");
    assert_eq!(count(FxCamera::looking([-50.0, 2.0, 0.0], [-1.0, 0.0, 0.0])), (0, 0));
    // From the middle, each particle is in front of at least one of two opposite cameras.
    let ahead = count(FxCamera::looking([10.0, 2.0, 0.0], [1.0, 0.0, 0.0]));
    let back = count(FxCamera::looking([10.0, 2.0, 0.0], [-1.0, 0.0, 0.0]));
    assert!(ahead.0 + back.0 >= all.0 && ahead.1 + back.1 >= all.1, "{ahead:?} {back:?} {all:?}");
    assert!(ahead.0 < all.0 && back.0 < all.0);
}

#[test]
fn ring_wraps_and_drains() {
    let mut smoke = smoke_type();
    smoke.max_particle_count = 16;
    let m = model(vec![smoke]);
    let mut s = ParticleSystem::new(5);
    let id = s.add_emitter(&m, &[]);
    run(&mut s, id);
    let n = s.live_count();
    assert!((8..=16).contains(&n), "{n} live");
    assert_eq!(s.frame(1000.0, &camera()).billboard_count(), n);
    s.update(10_000);
    assert_eq!(s.live_count(), 0);
    run_from(&mut s, id, 20_000);
    assert!(s.live_count() > 0);
    s.clear();
    assert_eq!(s.live_count(), 0);
    assert_eq!(s.frame(21_000.0, &camera()).billboard_count(), 0);
}

#[test]
fn smoke_rises_and_fades() {
    let m = model(vec![smoke_type()]);
    let mut s = ParticleSystem::new(3);
    let id = s.add_emitter(&m, &[]);
    s.set_emitter(id, true, EmitParams::default());
    s.update(0);
    s.set_emitter(id, false, EmitParams::default());
    let cam = camera();
    let early = s.frame(100.0, &cam).billboards[0].billboards[0];
    let late = s.frame(900.0, &cam).billboards[0].billboards[0];
    assert!(late.position[1] > early.position[1]);
    assert!(late.size[1] > early.size[1]);
    assert!(late.color[3] <= early.color[3]);
}

#[test]
#[ignore = "needs the installed game packs"]
fn parses_every_particle_model() {
    let dir = tmf_paths::find_packs(None).expect("packs");
    let packs = tmf_pak::PackSet::open(&dir).expect("open packs");
    let mut files = 0;
    let mut types = 0;
    let mut failures = Vec::new();
    let mut seen = std::collections::BTreeMap::new();
    let catalog = tmf_gbx::PathCatalog::build(&packs);
    for e in packs.list() {
        if e.class_id != 0x0805_b000 {
            continue;
        }
        files += 1;
        let a = tmf_gbx::archive::read_archive(packs.open_stream_ref(e.file_ref).expect("stream"));
        let name = format!("{}:{}", e.pack, catalog.plain_path(e.file_ref).unwrap_or(e.path));
        if !a.verified() {
            failures.push(format!("{name}: {:?}", a.stop.map(|s| s.message)));
            continue;
        }
        let plain = catalog.plain_path(e.file_ref).unwrap_or(e.path).to_string();
        match ParticleModel::from_archive(&a, &plain) {
            Ok(m) => {
                types += m.types.len();
                seen.insert(m.short_name().to_string(), m.types.len());
                for t in &m.types {
                    assert!(t.life > 0.0 && t.max_particle_count > 0, "{name}");
                }
            }
            Err(err) => failures.push(format!("{name}: {err}")),
        }
    }
    eprintln!("{files} files, {types} particle types, models: {seen:?}");
    assert!(failures.is_empty(), "{failures:#?}");
    assert!(files >= 39, "{files} files");
    // Every vehicle model loads by its plain path, and resolves a texture.
    for p in VEHICLE_MODELS {
        let m = ParticleModel::load(&packs, p).unwrap_or_else(|e| panic!("{p}: {e}"));
        for t in &m.types {
            let mat = t.material_path.as_deref().expect("material");
            // The light trail shader is procedural (no bitmap).
            if !mat.contains("LightTrail") {
                assert!(resolve_texture(&packs, mat).is_some(), "{p}: no texture for {mat}");
            }
        }
    }
}

#[test]
#[ignore = "needs the installed game packs"]
fn reads_every_vehicle_struct() {
    use tmf_fx::{EmitterKind, EmitterTable, VehicleStruct};
    let dir = tmf_paths::find_packs(None).expect("packs");
    let packs = tmf_pak::PackSet::open(&dir).expect("open packs");
    for v in [VehicleStruct::StadiumCar, VehicleStruct::TmCars, VehicleStruct::TmCarsSunrise] {
        let t = EmitterTable::load(&packs, v).unwrap_or_else(|e| panic!("{v:?}: {e}"));
        let stand_in = EmitterTable::stand_in(v);
        eprintln!("{v:?}: {} emitters, lights {:?}", t.emitters.len(), t.lights);
        assert_eq!(t.emitters.len(), stand_in.emitters.len(), "{v:?}");
        let sliding = |t: &EmitterTable| t.emitters.iter().map(|e| e.needs_sliding).collect::<Vec<_>>();
        assert_eq!(sliding(&t), sliding(&stand_in), "{v:?}");
        for (a, b) in t.emitters.iter().zip(&stand_in.emitters) {
            assert_eq!(a.kind, b.kind);
            assert_eq!(a.wheel, b.wheel);
            assert_eq!(a.surfaces, b.surfaces);
            assert_eq!(a.needs_skid, b.needs_skid);
            assert_eq!(a.intensity, b.intensity);
            assert_eq!(a.speed, b.speed);
            for (x, y) in a.models.iter().zip(&b.models) {
                assert_eq!(x.as_deref().map(str::to_ascii_lowercase), y.as_deref().map(str::to_ascii_lowercase));
            }
            for k in 0..3 {
                assert!((a.loc_pos[k] - b.loc_pos[k]).abs() < 1e-4);
                for j in 0..3 {
                    assert!((a.loc_rot[k][j] - b.loc_rot[k][j]).abs() < 2e-3, "{v:?} rot");
                }
            }
        }
        assert!(t.emitters.iter().any(|e| e.kind == EmitterKind::Water));
    }
}

#[test]
#[ignore = "needs the installed game packs"]
fn grass_marks_are_dark_green_not_white() {
    let dir = tmf_paths::find_packs(None).expect("packs");
    let packs = tmf_pak::PackSet::open(&dir).expect("open packs");
    let m = ParticleModel::load(&packs, r"Vehicles\MotionParticleEmitterModel\GrassMark.ParticleModel.Gbx").expect("model");
    let mut ground = 0;
    for t in &m.types {
        let Some(mat) = t.material_path.as_deref() else { continue };
        let tt = resolve_type_texture(&packs, mat);
        eprintln!("{mat}: {:?}", tt);
        if mat.contains("GrassMarkGround") {
            ground += 1;
            assert!(tt.path.as_deref().is_some_and(|p| p.contains("Intens")), "{mat}");
            let [r, g, b, a] = tt.tint;
            assert!(g > r && g > b && g < 0.6 && a < 0.6, "{mat}: tint {:?}", tt.tint);
        }
    }
    assert!(ground > 0);
}
