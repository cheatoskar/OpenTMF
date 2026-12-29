//! Pictures of a car in portals on a track of the game, by the ways the race takes: physics, `PortalSim`, `Sight`, the
//! halves and the views. Alone, with `TMF_EXPERIMENT` unset: `cargo test -p tmf-client --features fv -- --ignored
//! pictures_of_a_car_in_portals`. They go to `testdata/portale` (git ignores it).

use crate::camera::{CamMode, Camera};
use crate::interp::{InterpolatedCar, interpolate};
use crate::modes::portal::{self, Portal, Triangles, World, through};
use crate::modes::portal::sim::{PortalSim, Shared, lock};
use crate::modes::portal::view::{self as portal_view, Cuts, PortalFrame};
use crate::sicht::Sight;
use crate::sim_thread::{Frame, SimView};
use crate::split::push_car;
use glam::{Mat3, Quat, Vec3};
use std::sync::Arc;
use tmf_modes::portals::Board;
use tmf_render::{CarHandle, SceneRenderer};
use tmf_scene::{CarMotion, Mode, RaceCamera, Simulation};

const SIZE: (u32, u32) = (1280, 800);

struct Studio {
    device: wgpu::Device,
    queue: wgpu::Queue,
    scene: SceneRenderer,
    car: CarHandle,
    portals: Shared,
    sim: PortalSim,
    sight: Sight,
    camera: Camera,
    view: SimView,
    dir: std::path::PathBuf,
}

impl Studio {
    fn pair(&mut self, a: Portal, b: Portal) {
        *lock(&self.portals) = Board::new(vec![[a.gate(), b.gate()]]);
    }

    /// The car on its wheels, `at` below its origin, looking along `ahead`.
    fn put(&mut self, at: Vec3, ahead: Vec3, speed: f32) {
        let z = (ahead - Vec3::Y * ahead.y).normalize();
        let rotation = Quat::from_mat3(&Mat3::from_cols(Vec3::Y.cross(z), Vec3::Y, z)).to_array();
        self.sim.set_motion(&CarMotion { position: at.to_array(), rotation, velocity: (z * speed).to_array(), angular_velocity: [0.0; 3] }).unwrap();
    }

    fn step(&mut self, ticks: u32) {
        for _ in 0..ticks {
            let s = self.sim.step(1).unwrap();
            let next = Arc::new(Frame::capture(&self.sim, s));
            self.view.prev = std::mem::replace(&mut self.view.curr, next);
            self.sight.refreshed(&mut self.view, &mut self.camera);
        }
    }

    fn at(&self) -> Vec3 {
        self.view.curr.snap.car.position.into()
    }

    /// The camera, the car and its halves of the last step.
    fn stage(&mut self, look: Option<(Vec3, Vec3)>, aspect: f32) -> (InterpolatedCar, tmf_render::Camera, Vec<tmf_render::DynamicObject>, Cuts) {
        let mut car = InterpolatedCar::default();
        interpolate(&self.view.prev, &self.view.curr, 1.0, &mut car);
        let camera = match look {
            Some((from, to)) => tmf_render::Camera::look_at(from, to, 1.1, aspect, 0.1, 5000.0),
            None => {
                self.camera.set_mode(CamMode::Race(RaceCamera::Close));
                self.camera.set_race_pose(&car.cams[0].expect("race camera"));
                self.sight.turn(&mut self.camera, car.car.position.into(), 0.01, 1);
                let c = &self.camera;
                tmf_render::Camera { view: c.view(), proj: c.proj(aspect), position: c.pos }
            }
        };
        let (mut out, mut cuts) = (Vec::new(), Cuts::new());
        push_car(Some(&self.car), &car, false, &mut out);
        if car.in_portal {
            portal_view::draw_halves(&self.portals, &car.car, 0, &mut out, &mut cuts);
        }
        (car, camera, out, cuts)
    }

    fn frame(&self, players: usize) -> PortalFrame {
        PortalFrame { on: true, doors: portal_view::doors(&lock(&self.portals)), aims: vec![None; players] }
    }

    /// `from` and `to`: a view from there; else the race camera, which looks through the portal.
    fn shoot(&mut self, name: &str, look: Option<(Vec3, Vec3)>) {
        let (car, camera, out, cuts) = self.stage(look, SIZE.0 as f32 / SIZE.1 as f32);
        let halves = cuts.len();
        self.scene.set_cuts(cuts);
        let frame = self.frame(1);
        // The first rounds ask for textures and wake the sun, the shadows and the reflections.
        let mut rgba = Vec::new();
        for _ in 0..12 {
            portal_view::draw(&mut self.scene, &frame, 0, &camera, &out);
            rgba = self.scene.capture(&camera, &out).unwrap().2;
            self.scene.wait_for_textures(std::time::Duration::from_secs(60));
        }
        let shot = crate::gfx::Screenshot { width: SIZE.0, height: SIZE.1, rgba };
        crate::screenshot::save(&self.dir.join(format!("{name}.png")), &shot).unwrap();
        println!("SHOT {name}: car {:?}, in a portal {}, {halves} cut parts, eye {:?}", car.car.position, car.in_portal, camera.position);
    }

    /// Views of a split screen beside each other.
    fn shoot_split(&mut self, name: &str, looks: &[(Vec3, Vec3)]) {
        let size = (SIZE.0 / looks.len() as u32, SIZE.1);
        self.scene.resize(size.0, size.1);
        let frame = self.frame(looks.len());
        let mut whole = image::RgbaImage::new(size.0 * looks.len() as u32, size.1);
        for _ in 0..12 {
            for (k, look) in looks.iter().enumerate() {
                let (_, camera, out, cuts) = self.stage(Some(*look), size.0 as f32 / size.1 as f32);
                self.scene.select_view(k);
                self.scene.skip_frame_updates(k > 0);
                self.scene.set_cuts(cuts);
                portal_view::draw(&mut self.scene, &frame, k, &camera, &out);
                let one = image::RgbaImage::from_raw(size.0, size.1, self.scene.capture(&camera, &out).unwrap().2).unwrap();
                image::imageops::replace(&mut whole, &one, i64::from(size.0) * k as i64, 0);
            }
            self.scene.wait_for_textures(std::time::Duration::from_secs(60));
        }
        self.scene.select_view(0);
        self.scene.skip_frame_updates(false);
        self.scene.resize(SIZE.0, SIZE.1);
        whole.save(self.dir.join(format!("{name}.png"))).unwrap();
        println!("SHOT {name}");
    }

    /// Time of a frame at 2560x1440, one after the other: drawing it and waiting for the GPU.
    fn measure(&mut self, name: &str, look: (Vec3, Vec3), on: bool) {
        let size = (2560, 1440);
        self.scene.resize(size.0, size.1);
        let (_, camera, out, cuts) = self.stage(Some(look), size.0 as f32 / size.1 as f32);
        self.scene.set_cuts(cuts);
        let frame = if on { self.frame(1) } else { PortalFrame::default() };
        let target = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("measure"),
            size: wgpu::Extent3d { width: size.0, height: size.1, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: tmf_render::OFFSCREEN_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let target = target.create_view(&Default::default());
        let mut times = Vec::new();
        for _ in 0..240 {
            let t = std::time::Instant::now();
            portal_view::draw(&mut self.scene, &frame, 0, &camera, &out);
            let mut enc = self.device.create_command_encoder(&Default::default());
            self.scene.render(&mut enc, &target, &camera, &out);
            self.queue.submit(Some(enc.finish()));
            let drawn = t.elapsed();
            self.device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
            times.push((t.elapsed(), drawn));
        }
        let mut times = times.split_off(40);
        times.sort_unstable();
        let (all, drawn) = times[times.len() / 2];
        println!("TIME {name}: {:.2} ms, {:.2} ms of it on the CPU", all.as_secs_f64() * 1e3, drawn.as_secs_f64() * 1e3);
        self.scene.resize(SIZE.0, SIZE.1);
    }
}

/// Two walls a car can drive up to, and two floors, well apart, the ones nearest to `start`. Where the track has too few
/// walls, a portal stands upright on open ground.
fn places(world: &World, start: Vec3) -> (Vec<Portal>, Vec<Portal>) {
    let ground = |p: Vec3| world.ray(p, Vec3::NEG_Y, 6.0).filter(|(_, n)| n.y > 0.999).map(|(d, _)| p.y - d);
    let mut spots: Vec<Vec3> = (-70..=70).flat_map(|x| (-70..=70).map(move |z| start + Vec3::new(x as f32 * 6.0, 2.0, z as f32 * 6.0))).collect();
    spots.sort_by(|a, b| a.distance(start).total_cmp(&b.distance(start)));
    let (mut walls, mut floors): (Vec<Portal>, Vec<Portal>) = Default::default();
    for &p in &spots {
        let far = |all: &[Portal], q: &Portal| all.iter().all(|o| o.center.distance(q.center) > 25.0);
        let Some(y) = ground(p) else { continue };
        if floors.len() < 2
            && let Some(q) = portal::place(world, p, (Vec3::NEG_Y + Vec3::Z * 0.2).normalize(), 0.0, 10.0)
            && q.normal.y > 0.999
            && far(&floors, &q)
            && p.distance(start) > 12.0
            && [Vec3::X, Vec3::NEG_X, Vec3::Z, Vec3::NEG_Z].iter().all(|d| ground(q.center + *d * 6.0 + Vec3::Y).is_some_and(|h| (h - y).abs() < 0.02) && world.ray(q.center + Vec3::Y, *d, 9.0).is_none())
        {
            floors.push(q);
        }
        for d in [Vec3::X, Vec3::NEG_X, Vec3::Z, Vec3::NEG_Z] {
            if walls.len() < 2
                && let Some(q) = portal::place(world, Vec3::new(p.x, y + portal::HALF.y, p.z), d, 0.0, 40.0)
                && q.normal.y.abs() < 0.02
                && far(&walls, &q)
                && [1.0, 4.0, 8.0, 12.0].iter().all(|s| ground(q.center + q.normal * *s).is_some_and(|h| (h - (q.center.y - portal::HALF.y)).abs() < 0.1))
            {
                walls.push(q);
            }
        }
    }
    println!("SHOT {} walls of the track, {} floors", walls.len(), floors.len());
    for p in spots {
        let Some(y) = ground(p).filter(|_| walls.len() < 2) else { continue };
        let q = Portal::new(Vec3::new(p.x, y + portal::HALF.y, p.z), Vec3::X, Vec3::Y);
        let clear = |d: Vec3| world.ray(q.center, d, 12.0).is_none() && [4.0, 8.0].iter().all(|s| ground(p + d * *s).is_some_and(|h| (h - y).abs() < 0.05));
        if p.distance(start) > 12.0 && walls.iter().chain(&floors).all(|o| o.center.distance(q.center) > 25.0) && [Vec3::X, Vec3::NEG_X, Vec3::Z, Vec3::NEG_Z].into_iter().all(clear) {
            walls.push(q);
        }
    }
    (walls, floors)
}

/// With a library that knows no portals the car jumps as a whole; it goes through with either.
#[test]
#[ignore = "needs the installed game and a replay in testdata"]
fn a_car_goes_through_with_any_library() {
    let file = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/C15-Speed_4869.Replay.Gbx");
    let physics = tmf_physics::ForeverSimulation::open(&tmf_paths::find_packs(None).expect("installed game"), &file, Mode::Live).unwrap();
    let track = physics.render_scene().unwrap();
    let portals = Shared::default();
    let (mut sim, jumps) = PortalSim::new(Box::new(physics), portals.clone(), Arc::default());
    let start = Vec3::from_array(sim.step(30).unwrap().car.position);
    let (walls, _) = places(&World::build(Triangles::of(&track)), start);
    let [a, b] = walls[..] else { panic!("no two walls") };
    *lock(&portals) = Board::new(vec![[a.gate(), b.gate()]]);
    for speed in [7.0, 20.0, 60.0] {
        // Friction would stop the slow one on a longer way.
        let (from, z) = (a.center + a.normal * 4.0 - Vec3::Y * (portal::HALF.y - 0.05), -a.normal);
        let rotation = Quat::from_mat3(&Mat3::from_cols(Vec3::Y.cross(z), Vec3::Y, z)).to_array();
        sim.set_motion(&CarMotion { position: from.into(), rotation, velocity: (z * speed).into(), angular_velocity: [0.0; 3] }).unwrap();
        let (seen, mut inside) = (jumps.count(), 0);
        let mut at = Vec3::ZERO;
        for _ in 0..200 {
            at = sim.step(1).unwrap().car.position.into();
            let m = sim.motion().unwrap();
            if a.height(at) > 0.0 && a.height(at) < 4.5 {
                let nose = Quat::from_array(m.rotation) * Vec3::Z;
                println!("  {:.2} m before it: {:.3} m over the sill, speed up {:.2} m/s, nose up {:.3}, as a whole {}", a.height(at), at.y - a.center.y + portal::HALF.y, m.velocity[1], nose.y, portal::leaps(&a, &m, 0.01));
            }
            inside += u32::from(sim.portal_inside().is_some());
            if jumps.count() > seen && sim.portal_inside().is_none() {
                break;
            }
        }
        println!("{speed} m/s: {inside} ticks half and half, {} jumps, at {at}, exit {}", jumps.count() - seen, b.center);
        assert!(jumps.count() == seen + 1 && at.distance(b.center) < 12.0);
        // After a jump the portals wait for a moment.
        sim.step(100).unwrap();
    }
}

/// The car at the start of the track in `file`, and the places for portals there.
fn studio(file: &std::path::Path, dir: std::path::PathBuf) -> (Studio, Vec<Portal>, Vec<Portal>) {
    // SAFETY: these tests run alone; nothing has asked for the experiments yet.
    unsafe { std::env::set_var("TMF_EXPERIMENT", "portal") };
    let packs = tmf_paths::find_packs(None).expect("installed game");
    let set = tmf_pak::PackSet::open(&packs).unwrap();
    let mood = tmf_mood::read::read_mood_for_file(&set, &std::fs::read(file).unwrap()).map(|m| m.1).ok();
    let physics = tmf_physics::ForeverSimulation::open(&packs, file, Mode::Live).unwrap();
    let (track, extras, model) = (physics.render_scene().unwrap(), physics.render_scene_extras().unwrap(), physics.car_model().unwrap());
    let cell = crate::session::start_textures(Some(packs));
    let textures = loop {
        match cell.get() {
            Some(t) => break t.clone(),
            None => std::thread::sleep(std::time::Duration::from_millis(20)),
        }
    };
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let adapter = pollster::block_on(instance.request_adapter(&Default::default())).unwrap();
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        required_features: tmf_render::wanted_features(&adapter),
        required_limits: tmf_render::wanted_limits(&adapter),
        ..Default::default()
    }))
    .unwrap();
    let mut scene = SceneRenderer::new(&device, &queue, tmf_render::OFFSCREEN_FORMAT, Default::default(), Some(&adapter));
    scene.resize(SIZE.0, SIZE.1);
    scene.set_time(Some(100.0));
    let gpu = crate::gfx::load_into(&mut scene, &track, extras.as_ref(), None, mood.as_ref(), textures, model.as_ref(), None).0;
    let portals = Shared::default();
    let (mut sim, jumps) = PortalSim::new(Box::new(physics), portals.clone(), Arc::default());
    let s = sim.step(30).unwrap();
    let start = Vec3::from_array(s.car.position);
    let first = Arc::new(Frame::capture(&sim, s));
    std::fs::create_dir_all(&dir).unwrap();
    let sight = Sight::new(Vec3::ZERO, jumps, portals.clone());
    let st = Studio { device, queue, scene, car: gpu.car.unwrap(), portals, sim, sight, camera: Camera::new(), view: SimView::still(first), dir };
    let (walls, floors) = places(&World::build(Triangles::of(&track)), start);
    println!("SHOT start {start}, walls {walls:?}, floors {floors:?}");
    (st, walls, floors)
}

#[test]
#[ignore = "needs a GPU, the installed game and a replay in testdata"]
fn pictures_of_a_car_in_portals() {
    let testdata = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata");
    let (mut st, walls, floors) = studio(&testdata.join("C15-Speed_4869.Replay.Gbx"), testdata.join("portale"));
    let foot = |p: &Portal| p.center - Vec3::Y * (portal::HALF.y - 0.05);
    let beside = |p: &Portal, side: f32, out: f32, up: f32| (foot(p) + p.right * side + p.normal * out + Vec3::Y * up, foot(p) + p.normal * 0.5 + Vec3::Y * 0.6);
    let [a, b] = walls[..] else { panic!("no two walls") };
    st.pair(a, b);
    st.put(foot(&a) + a.normal * 0.4, -a.normal, 0.0);
    st.step(300);
    st.shoot("wand-hier", Some(beside(&a, 5.0, 5.0, 2.0)));
    st.shoot("wand-hier-seite", Some(beside(&a, 7.0, 0.8, 1.2)));
    st.shoot("wand-dort", Some(beside(&b, 5.0, 5.0, 2.0)));
    st.shoot("wand-dort-seite", Some(beside(&b, -7.0, 0.8, 1.2)));
    st.shoot("wand-kamera", None);

    // Through, with the camera behind the car.
    st.put(foot(&a) + a.normal * 9.0, -a.normal, 12.0);
    let mut names = ["fahrt-1-davor", "fahrt-2-halb", "fahrt-3-drueben", "fahrt-4-kamera-noch-hier", "fahrt-5-kamera-drueben"].iter();
    let mut marks = [4.0, 0.6, -0.6, -4.5, -8.0].iter().peekable();
    let home = through(&b, &a);
    for _ in 0..400 {
        st.step(1);
        let p = if st.at().distance(b.center) < st.at().distance(a.center) { home.point(st.at()) } else { st.at() };
        if marks.peek().is_some_and(|m| a.height(p) < **m) {
            marks.next();
            st.shoot(names.next().unwrap(), None);
        }
    }

    let [p, q] = floors[..] else { panic!("no two floors") };
    st.pair(p, q);
    st.put(p.center + Vec3::Y * 0.3, p.up, 0.0);
    st.step(1200);
    let over = |p: &Portal| (p.center + p.right * 5.0 - p.up * 4.0 + Vec3::Y * 3.0, p.center);
    st.shoot("boden-hier", Some(over(&p)));
    st.shoot("boden-dort", Some(over(&q)));
    // Nose first into a hole that leads out of a wall.
    st.pair(p, a);
    st.put(p.center - p.up * 4.5 + Vec3::Y * 0.05, p.up, 4.0);
    st.step(400);
    st.shoot("boden-nase", Some(over(&p)));
    st.shoot("boden-nase-wand", Some(beside(&a, 5.0, 5.0, 2.0)));
}

/// Portals seen through portals, and what they cost: `TMF_SHOTS=<folder>`, `TMF_SHOT_TRACK=<replay or track>`.
#[test]
#[ignore = "needs a GPU, the installed game, TMF_SHOTS and TMF_SHOT_TRACK"]
fn pictures_of_portals_behind_portals() {
    let folder = |k: &str| std::path::PathBuf::from(std::env::var_os(k).unwrap_or_else(|| panic!("{k} is not set")));
    let (mut st, walls, floors) = studio(&folder("TMF_SHOT_TRACK"), folder("TMF_SHOTS"));
    let (a, floor) = (walls[0], floors[0]);
    let foot = a.center - Vec3::Y * (portal::HALF.y - 0.05);
    let from = |side: f32, out: f32, up: f32| foot + a.right * side + a.normal * out + Vec3::Y * up;
    let across = Portal::new(a.center + a.normal * 24.0, -a.normal, Vec3::Y);
    st.put(from(1.0, 8.0, 0.0), -a.normal, 0.0);
    st.step(200);

    st.pair(a, across);
    let (tunnel, aslant) = ((from(-0.6, 13.0, 2.6), from(0.0, 0.0, 2.4)), (from(-4.0, 11.0, 3.2), from(0.0, 0.0, 2.4)));
    st.shoot("gegenueber", Some(tunnel));
    st.shoot("gegenueber-schraeg", Some(aslant));
    st.shoot_split("geteilt", &[tunnel, (from(3.0, 12.0, 3.0), across.center)]);
    let close = (from(0.0, 5.0, 2.6), from(0.0, 0.0, 2.5));
    st.measure("without portals", close, false);
    st.measure("opposite, close", close, true);

    let beside = Portal::new(a.center + a.right * 7.0, a.normal, Vec3::Y);
    st.pair(a, beside);
    let both = (from(3.5, 12.0, 3.2), from(3.5, 0.0, 2.2));
    st.shoot("eine-wand", Some(both));
    // Another pair faces the wall both ends of the first hang on.
    let far = [-3.5, 10.5].map(|x| Portal::new(a.center + a.right * x + a.normal * 24.0, -a.normal, Vec3::Y));
    *lock(&st.portals) = Board::new(vec![[a.gate(), beside.gate()], far.map(|p| p.gate())]);
    st.shoot("eine-wand-zweites-paar", Some(both));
    st.measure("two pairs", both, true);

    st.pair(floor, Portal::new(floor.center + floor.up * 9.0 + Vec3::Y * portal::HALF.y, -floor.up, Vec3::Y));
    let over = floor.center - floor.up * 6.0 + floor.right * 3.0 + Vec3::Y * 5.0;
    st.shoot("boden-und-wand", Some((over, floor.center + floor.up * 3.0)));
    // Half through the floor of the car's way.
    st.pair(a, across);
    st.put(from(0.0, 0.4, 0.0), -a.normal, 0.0);
    st.step(300);
    st.shoot("halb-durch", Some((from(-3.0, 10.0, 3.0), from(0.0, 0.0, 1.5))));
}
