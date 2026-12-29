//! Pictures of the items beside a car on a track of the game, drawn as in a race. `TMF_SHOTS=<folder>` and
//! `TMF_SHOT_TRACK=<replay or track>`: `cargo test -p tmf-client --features fv -- --ignored pictures_of_the_items`.

use glam::{Quat, Vec3};
use tmf_scene::{Mode, Simulation};

use std::sync::Mutex;
use tmf_modes::items::{BoxSpot, Item, Walls};
use tmf_modes::PlayerTick;

use super::items::Items;
use super::tests::Still;
use super::*;
use crate::interp::{InterpolatedCar, interpolate};
use crate::sim_thread::Frame;

/// `TMF_SHOT_SIZE=2560x1440`; 1600x900 without it.
fn size() -> (u32, u32) {
    let asked = std::env::var("TMF_SHOT_SIZE").ok();
    let asked = asked.as_deref().and_then(|s| s.split_once('x')).and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?)));
    asked.unwrap_or((1600, 900))
}

/// Metres from the start to the place of the pictures.
const AHEAD: f32 = 26.0;

pub(super) fn folder() -> std::path::PathBuf {
    std::env::var_os("TMF_SHOTS").expect("TMF_SHOTS is not set").into()
}

/// A track in the renderer of the game.
pub(super) struct Stage {
    pub scene: SceneRenderer,
    pub gpu: crate::gfx::TrackGpu,
    track: RenderScene,
    sim: tmf_physics::ForeverSimulation,
    course: Course,
}

impl Stage {
    pub fn new(file: &Path) -> Stage {
        let packs = tmf_paths::find_packs(None).expect("installed game");
        tmf_track3d::pieces::physics::install();
        let set = tmf_pak::PackSet::open(&packs).unwrap();
        let mood = tmf_mood::read::read_mood_for_file(&set, &std::fs::read(file).unwrap()).map(|m| m.1).ok();
        let sim = tmf_physics::ForeverSimulation::open(&packs, file, Mode::Live).unwrap();
        let (mut track, extras, model) = (sim.render_scene().unwrap(), sim.render_scene_extras().unwrap(), sim.car_model().unwrap());
        let text = tmf_editor::mode_chunk::read(&std::fs::read(file).unwrap()).ok().flatten();
        let course = text.and_then(|t| tmf_modes::objects::Course::parse(&t).ok()).unwrap_or_default();
        super::portal::panel::lay(&mut track, &tmf_modes::portals::surfaces(course.portals()));
        if let Some(p) = tmf_modes::football::Pitch::of(&course.objects) {
            super::football::start::hide_gates(&p, &mut track, &sim.instance_block_names().unwrap().unwrap());
        }
        let cell = crate::session::start_textures(Some(packs));
        let textures = loop {
            match cell.get() {
                Some(t) => break crate::track3d::with_panels(t.clone()),
                None => std::thread::sleep(Duration::from_millis(20)),
            }
        };
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let adapter = pollster::block_on(instance.request_adapter(&Default::default())).unwrap();
        let wanted = wgpu::DeviceDescriptor { required_features: tmf_render::wanted_features(&adapter), required_limits: tmf_render::wanted_limits(&adapter), ..Default::default() };
        let (device, queue) = pollster::block_on(adapter.request_device(&wanted)).unwrap();
        let mut scene = SceneRenderer::new(&device, &queue, tmf_render::OFFSCREEN_FORMAT, Default::default(), Some(&adapter));
        scene.resize(size().0, size().1);
        scene.set_time(Some(100.0));
        let gpu = crate::gfx::load_into(&mut scene, &track, extras.as_ref(), None, mood.as_ref(), textures, model.as_ref(), None).0;
        Stage { scene, gpu, track, sim, course }
    }

    /// The gates, lifts, plates, switches, cubes and towers of the track: `pose` as for [`Machines::show`], or as they are at first.
    /// `on`: with every channel switched on.
    pub fn machines(&mut self, pose: Option<&[f32]>, on: bool) -> Vec<DynamicObject> {
        let mut machines = super::machines::Machines::new(&self.course, true, true);
        let mut signs = super::coop::Signs::new(&self.course, None);
        machines.load(&mut self.scene);
        signs.load(&mut self.scene);
        let mut devices = super::devices::shown(&self.course, Some(Faces::of(&self.track)), 0, on);
        devices.load(&mut self.scene);
        pose.iter().for_each(|p| machines.show(p));
        let plates = self.course.objects.iter().filter(|o| matches!(o, tmf_modes::objects::Object::Plate { .. })).count();
        let view = tmf_modes::View { on: if on { !0 } else { 0 }, lifts: if on { !0 } else { 0 }, plates: vec![on; plates], cars: vec![tmf_modes::CarView { closed: if on { 0 } else { !0 }, ..Default::default() }], ..Default::default() };
        let mut out = [Vec::new()];
        machines.draw(&view, 0, 0.0, &[], &mut out, |_| {});
        let car = CarState::default();
        let cars = [&car];
        let mut moment = Moment { now: std::time::Instant::now(), time: 0.0, view: &view, was: &view, alpha: 0.0, flight: 0.0, cars: &[], first: 0, seats: 1, columns: &[0.0; crate::split::MAX_PLAYERS] };
        signs.draw(&moment, &mut out);
        moment.cars = &cars;
        devices.draw(&moment, &mut out, &mut Out { noises: Vec::new(), notes: vec![None] });
        let [out] = out;
        out
    }

    /// The car as it stands at the start, and the faces of the track.
    pub fn start_car(&mut self) -> (InterpolatedCar, Arc<Faces>) {
        let snap = self.sim.step(30).unwrap();
        let frame = Frame::capture(&mut self.sim, snap);
        let mut car = InterpolatedCar::default();
        interpolate(&frame, &frame, 1.0, &mut car);
        (car, Faces::of(&self.track))
    }

    pub fn picture(&mut self, camera: &tmf_render::Camera, objects: &[DynamicObject]) -> Vec<u8> {
        let mut rgba = Vec::new();
        // The first rounds ask for textures and wake the sun, the shadows and the reflections.
        for _ in 0..12 {
            rgba = self.scene.capture(camera, objects).unwrap().2;
            self.scene.wait_for_textures(Duration::from_secs(60));
        }
        rgba
    }

    /// A square picture as track files carry it: 256 pixels, upside down.
    pub fn preview(&mut self, file: &Path, camera: &tmf_render::Camera, objects: &[DynamicObject]) {
        let ((w, h), rgba) = (size(), self.picture(camera, objects));
        let whole = image::RgbaImage::from_raw(w, h, rgba).unwrap();
        let square = image::imageops::crop_imm(&whole, (w - h) / 2, 0, h, h).to_image();
        let small = image::imageops::resize(&square, 256, 256, image::imageops::FilterType::Triangle);
        image::DynamicImage::ImageRgba8(image::imageops::flip_vertical(&small)).to_rgb8().save(file).unwrap();
    }

    pub fn save(&mut self, name: &str, camera: &tmf_render::Camera, objects: &[DynamicObject], puffs: Option<&Puffs>) {
        crate::fx::ClientFx::draw_all(&mut [], &mut self.scene, camera, puffs);
        let rgba = self.picture(camera, objects);
        crate::screenshot::save(&folder().join(format!("{name}.png")), &crate::gfx::Screenshot { width: size().0, height: size().1, rgba }).unwrap();
        println!("SHOT {name}: {} objects", objects.len());
    }
}

/// `TMF_SHOT_ONLY=stern,explosion`: only pictures whose name begins like that.
pub(super) fn wanted(name: &str) -> bool {
    std::env::var("TMF_SHOT_ONLY").map_or(true, |w| w.split(',').any(|w| name.starts_with(w)))
}

#[test]
#[ignore = "needs a GPU, the installed game, TMF_SHOTS and TMF_SHOT_TRACK"]
fn pictures_of_the_items() {
    let mut stage = Stage::new(Path::new(&std::env::var_os("TMF_SHOT_TRACK").expect("TMF_SHOT_TRACK is not set")));
    if wanted("wolken") {
        let mut p = crate::modes::items::fx::picture();
        p.mips[0].chunks_exact_mut(4).for_each(|c| {
            let a = u32::from(c[3]);
            (0..3).for_each(|i| c[i] = ((u32::from(c[i]) * a + 90 * (255 - a)) / 255) as u8);
            c[3] = 255;
        });
        crate::screenshot::save(&folder().join("wolken.png"), &crate::gfx::Screenshot { width: p.width, height: p.height, rgba: p.mips.remove(0) }).unwrap();
    }
    let sim = &mut stage.sim;
    let snap = sim.step(30).unwrap();
    let frame = Frame::capture(sim, snap);
    let mut car = InterpolatedCar::default();
    interpolate(&frame, &frame, 1.0, &mut car);
    let faces = Faces::of(&stage.track);
    let road = |p: Vec3| {
        let (from, to) = (p + Vec3::Y * 2.0, p - Vec3::Y * 6.0);
        let (share, n) = faces.face(from.to_array(), to.to_array()).expect("road below");
        (from + (to - from) * share, Vec3::from_array(n))
    };
    // Off the ramp of the start, on the open road.
    let (at, q) = (Vec3::from_array(car.car.position), Quat::from_array(car.car.rotation).normalize());
    let (there, up) = road(at + q * Vec3::Z * AHEAD);
    let (at, q) = (there + up * (at.y - road(at).0.y), Quat::from_rotation_arc(Vec3::Y, up) * q);
    (car.car.position, car.car.rotation) = (at.to_array(), q.to_array());
    // To the left, up and ahead of the car.
    let place = |x: f32, y: f32, z: f32| at + q * Vec3::new(x, y, z);
    let low = |x: f32, z: f32| (road(place(x, 0.0, z)).0 + Vec3::Y * 0.4).to_array();
    let shot = |item: Item, x: f32, z: f32| (item, low(x, z - 0.6), low(x, z));
    let own = tmf_modes::CarView::default();
    let with = |car: tmf_modes::CarView| View { cars: vec![car], ..Default::default() };
    let rolling = View {
        shots: vec![shot(Item::Dart, 2.6, 3.0), shot(Item::Tracer, -2.6, 3.0), shot(Item::Comet, 0.0, 6.0), shot(Item::Bomb, 3.0, 7.0)],
        traps: vec![(Item::Oil, low(-3.0, 6.5)), (Item::Clamp, low(-1.5, 9.0))],
        fences: vec![[low(-6.0, 14.0), low(6.0, 14.0)]],
        boxes: vec![true; 3],
        ..with(own)
    };
    let boxes = [-3.0, 0.0, 3.0].map(|x| road(place(x, 0.0, 11.0))).map(|(p, n)| BoxSpot { ground: p.to_array(), up: n.to_array() });
    let shots: [(&str, View, bool, Vec3, Vec3); 7] = [
        ("items-neben-auto", rolling.clone(), false, place(-4.5, 2.4, -5.5), place(0.3, 0.2, 5.0)),
        ("items-fahrkamera", rolling.clone(), false, place(0.0, 2.6, -8.5), place(0.0, 0.6, 6.0)),
        ("items-nah", rolling, false, place(4.6, 1.0, 0.6), place(2.2, 0.0, 4.6)),
        ("stern", with(tmf_modes::CarView { surge: true, ..own }), false, place(-4.0, 2.4, -6.5), place(0.0, 0.4, 0.0)),
        ("schild", with(tmf_modes::CarView { shield: true, ..own }), false, place(-4.0, 2.4, -6.5), place(0.0, 0.4, 0.0)),
        ("treffer", with(tmf_modes::CarView { spinning: true, ..own }), false, place(-4.0, 2.4, -6.5), place(0.0, 0.4, 0.0)),
        ("explosion", with(own), true, place(0.0, 3.2, -9.0), place(0.0, 0.6, 8.0)),
    ];
    let hub = Arc::new(Still(Mutex::new(View::default())));
    let mut face = Items::new(Some(faces.clone()), 1);
    face.rows = boxes.to_vec();
    let mut modes = Modes::new(vec![(&items::MODE, Box::new(face))], hub.clone(), 0, 1, &Arc::default(), false);
    modes.load_shapes(&mut stage.scene);
    for (name, view, blast, from, to) in shots.into_iter().filter(|s| wanted(s.0)) {
        *hub.0.lock().unwrap() = view;
        let now = Instant::now();
        modes.frame(now, 1.0, &[&car.car], &mut [Vec::new()]);
        let face = modes.face::<Items>();
        face.blasts.clear();
        face.knocks = if name == "treffer" { vec![(0, now.checked_sub(Duration::from_millis(90)).unwrap())] } else { Vec::new() };
        if blast {
            face.blasts = vec![(Vec3::from_array(low(0.0, 9.0)), now.checked_sub(Duration::from_millis(230)).unwrap())];
        }
        let mut out = vec![Vec::new()];
        crate::split::push_car(stage.gpu.car.as_ref(), &car, false, &mut out[0]);
        let before = out[0].len();
        modes.frame(now, 1.0, &[&car.car], &mut out);
        assert!(out[0].len() > before || modes.puffs().is_some_and(|p| !p.is_empty()), "{name}");
        let camera = tmf_render::Camera::look_at(from, to, 1.1, size().0 as f32 / size().1 as f32, 0.1, 5000.0);
        stage.save(name, &camera, &out[0], modes.puffs());
    }
}

/// Seconds after the start of an author's run, and what the car behind does there.
struct Ride {
    name: &'static str,
    track: &'static str,
    /// Tick of the car ahead at which the one behind uses its item; 0: the first after which a bomb lies in full view.
    from: usize,
    /// Ticks between the two cars.
    lead: usize,
    item: Item,
    /// Pictures so many ticks after that.
    after: &'static [usize],
    /// Seen by the car ahead that looks back.
    back: bool,
}

const RIDES: [Ride; 7] = [
    Ride { name: "fahrt-gruen", track: "C15", from: 900, lead: 130, item: Item::Dart, after: &[12, 30], back: false },
    Ride { name: "fahrt-dreifach", track: "C15", from: 900, lead: 130, item: Item::Volley, after: &[14], back: false },
    Ride { name: "fahrt-rot", track: "C15", from: 900, lead: 130, item: Item::Tracer, after: &[14, 90], back: false },
    Ride { name: "fahrt-rot-hinten", track: "C15", from: 900, lead: 130, item: Item::Tracer, after: &[90], back: true },
    Ride { name: "fahrt-bombe", track: "C15", from: 900, lead: 400, item: Item::Bomb, after: &[30, 70], back: false },
    Ride { name: "fahrt-explosion", track: "C15", from: 0, lead: 400, item: Item::Bomb, after: &[164, 172, 190, 230, 280], back: false },
    Ride { name: "fahrt-stern", track: "C15", from: 900, lead: 130, item: Item::Surge, after: &[20, 45], back: false },
];

/// Where a bomb goes off on the road straight ahead of its owner.
fn bomb_in_view(d: &rides::Drive, lead: usize) -> usize {
    let fits = |from: &usize| {
        let mut game = Game::new(1, 1).with_items(Vec::new(), Some(d.faces.clone()));
        game.give(0, Item::Bomb);
        for t in 0..150 {
            let tick = PlayerTick { button: t == 0, ..d.ticks[from - lead + t] };
            game.tick(&[Some(tick)], &mut tmf_modes::Outcome::default());
        }
        let car = d.ticks[from - lead + 149].motion;
        let bomb = game.view().shots.first().map(|s| Quat::from_array(car.rotation).inverse() * (Vec3::from_array(s.2) - Vec3::from_array(car.position)));
        bomb.is_some_and(|b| (18.0..50.0).contains(&b.z) && b.x.abs() < 5.0 && (0.2..1.5).contains(&b.y))
    };
    (lead + 350..d.ticks.len()).step_by(20).find(fits).expect("a straight road")
}

#[test]
#[ignore = "needs a GPU, the installed game and TMF_SHOTS"]
fn pictures_of_a_ride() {
    let mut tracks: Vec<&str> = RIDES.iter().filter(|r| wanted(r.name)).map(|r| r.track).collect();
    tracks.dedup();
    for track in tracks {
        let file = rides::replays(track).remove(0);
        let mut stage = Stage::new(&file);
        let d = rides::drive(&file);
        for r in RIDES.iter().filter(|r| r.track == track && wanted(r.name)) {
            let hub = Arc::new(Still(Mutex::new(View::default())));
            let mut modes = Modes::new(vec![(&items::MODE, Box::new(Items::new(Some(d.faces.clone()), 2)))], hub.clone(), 0, 2, &Arc::default(), false);
            modes.load_shapes(&mut stage.scene);
            let mut game = Game::new(2, 1).with_items(Vec::new(), Some(d.faces.clone()));
            let start = Instant::now();
            let r = Ride { from: if r.from == 0 { bomb_in_view(&d, r.lead) } else { r.from }, ..*r };
            for t in r.lead.max(r.from - 300)..=r.from + r.after.iter().max().unwrap() {
                let at = [t - r.lead, t.min(d.ticks.len() - 1)];
                let mut ticks = at.map(|i| d.ticks[i]);
                if t == r.from {
                    game.give(0, r.item);
                    ticks[0].button = true;
                }
                game.tick(&ticks.map(Some), &mut tmf_modes::Outcome::default());
                *hub.0.lock().unwrap() = game.view();
                let cars = at.map(|i| {
                    let mut car = InterpolatedCar::default();
                    interpolate(&d.frames[i], &d.frames[i], 1.0, &mut car);
                    car
                });
                let mut out = vec![Vec::new()];
                cars.iter().for_each(|c| crate::split::push_car(stage.gpu.car.as_ref(), c, crate::body_tilt_enabled(), &mut out[0]));
                modes.frame(start + Duration::from_millis(10 * t as u64), 1.0, &[&cars[0].car, &cars[1].car], &mut out);
                if t < r.from || !r.after.contains(&(t - r.from)) {
                    continue;
                }
                let camera = if r.back {
                    let (p, q) = (Vec3::from_array(cars[1].car.position), Quat::from_array(cars[1].car.rotation));
                    tmf_render::Camera::look_at(p + q * Vec3::new(1.2, 2.2, 7.0), p + q * Vec3::new(0.0, 0.0, -8.0), 1.1, size().0 as f32 / size().1 as f32, 0.1, 5000.0)
                } else {
                    let c = cars[0].cams[0].expect("race camera");
                    let from = Vec3::from_array(c.position);
                    let mut camera = tmf_render::Camera::look_at(from, from + Vec3::from_array(c.forward), 1.1, size().0 as f32 / size().1 as f32, 0.1, 5000.0);
                    camera.view = glam::camera::rh::view::look_at_mat4(from, from + Vec3::from_array(c.forward), Vec3::from_array(c.up));
                    camera
                };
                stage.save(&format!("{}-{}", r.name, t - r.from), &camera, &out[0], modes.puffs());
            }
        }
    }
}

/// The same picture without a line of the items being run, with the ways a race takes when they are off, and with items on
/// while nothing is there.
#[test]
#[ignore = "needs a GPU, the installed game and TMF_SHOT_TRACK"]
fn without_items_no_pixel_differs() {
    let mut stage = Stage::new(Path::new(&std::env::var_os("TMF_SHOT_TRACK").expect("TMF_SHOT_TRACK is not set")));
    let snap = stage.sim.step(30).unwrap();
    let frame = Frame::capture(&stage.sim, snap);
    let mut car = InterpolatedCar::default();
    interpolate(&frame, &frame, 1.0, &mut car);
    let (p, q) = (Vec3::from_array(car.car.position), Quat::from_array(car.car.rotation));
    let camera = tmf_render::Camera::look_at(p + q * Vec3::new(-4.0, 2.4, -6.5), p, 1.1, size().0 as f32 / size().1 as f32, 0.1, 5000.0);
    let mut objects = Vec::new();
    crate::split::push_car(stage.gpu.car.as_ref(), &car, false, &mut objects);
    let bare = stage.picture(&camera, &objects);
    assert!(bare == stage.picture(&camera, &objects), "two pictures of the same are the same");
    assert!(bare.chunks(4).any(|c| c != &bare[..4]), "something is to be seen");

    // Nothing is switched on: the simulation comes back as it was, and there is no `Modes` that a frame could ask.
    assert!(registry::running().next().is_none());
    let fake = || super::tests::fake();
    let (first, others, modes) = attach(fake(), vec![fake()], &Arc::default(), Players::Several, None, &stage.track, &[], false);
    assert!(modes.is_none() && others.len() == 1 && first.mode() == Mode::Live);
    crate::fx::ClientFx::draw_all(&mut [], &mut stage.scene, &camera, modes.as_ref().and_then(Modes::puffs));
    assert!(bare == stage.picture(&camera, &objects), "items off");

    let hub = Arc::new(Still(Mutex::new(View { cars: vec![Default::default()], ..Default::default() })));
    let mut modes = Modes::new(vec![(&items::MODE, Box::new(Items::new(Some(Faces::of(&stage.track)), 1)))], hub, 0, 1, &Arc::default(), false);
    modes.load_shapes(&mut stage.scene);
    let mut out = [objects.clone()];
    modes.frame(Instant::now(), 1.0, &[&car.car], &mut out);
    assert_eq!(out[0].len(), objects.len());
    crate::fx::ClientFx::draw_all(&mut [], &mut stage.scene, &camera, modes.puffs());
    assert!(bare == stage.picture(&camera, &out[0]), "items on, nothing there");
    println!("three pictures of {} x {} without a different byte", size().0, size().1);
}
