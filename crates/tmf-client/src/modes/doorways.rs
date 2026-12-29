//! Gates in openings with a real car, on level ground and in the tunnel of a tower, and as pictures there.

use std::sync::Mutex;

use glam::{Quat, Vec3};
use tmf_modes::objects::{GateKind, Object};
use tmf_physics::ForeverSimulation;
use tmf_scene::{Mode, Simulation};
use tmf_track3d::pieces::cut::{Cut, Form, Opening};
use tmf_track3d::pieces::doors::{self, OwnGate, Seat};
use tmf_track3d::pieces::{GameBlock, Ground, ModelFile, Piece, Pieces, Pose, Shape, pack};

use super::shots::Stage;
use super::tests::Still;
use super::yard::{Yard, at, data, run_at};
use super::*;

/// `opens` for a car on the area.
const FOR_CARS: &str = "opens 16 60 20 all hold cars 1 16";

#[test]
fn a_gate_in_an_opening_stops_a_real_car_or_lets_it_through_as_the_others() {
    let Some(free) = run_at("lift 90 0 0 0 8 8 0 5 0 5 beat 9 9", 30.0) else { return };
    for kind in ["slide", "roll", "iris"] {
        // The foot of a round one is under the road.
        for (form, foot, size) in [("square", 0.0, "14 8"), ("arch", -0.2, "14 8"), ("round", -2.0, "14 14")] {
            let gate = |rest: &str| run_at(&format!("gate 0 {foot} 60 0 {size} 1 {kind} in {form} 0 0 {rest}"), 30.0).unwrap();
            let (shut, open) = (gate(""), gate(FOR_CARS));
            println!("{kind} {form}: shut {shut}, for cars {open}, free {free}");
            assert!((55.0..60.0).contains(&shut), "{kind} {form}: its middle comes to {shut}");
            assert!((free - open).abs() < 0.01, "{kind} {form}: {open}, without a gate {free}");
        }
    }
    // One that leans towards the car, and one that leans away.
    for pitch in [-20, 20] {
        let z = run_at(&format!("gate 0 0 60 0 14 8 1 slide in square {pitch} 0"), 30.0).unwrap();
        assert!((54.0..61.0).contains(&z), "leans by {pitch}: {z}");
    }
}

/// Every condition once, so that it opens and so that it does not; free-standing or not makes no difference to it.
#[test]
fn a_gate_asks_its_own_conditions_of_a_real_car() {
    let through = |rule: &str, more: &str, fit: &str| run_at(&format!("gate 0 0 60 0 14 8 7 slide {fit}opens 14 55 20 {rule}\n{more}"), 30.0).map(|z| z > 90.0);
    let plate = "plate 0 0 20 0 14 6 5 latch";
    for (rule, more, opens) in [
        ("all latch on 5", plate, true),
        ("all latch on 5", "", false),
        ("all latch speed 60 1000", "", true),
        ("all latch speed 300 1000", "", false),
        ("all hold cars 1 16", "", true),
        // Alone two cars are not asked for.
        ("all hold cars 2 16", "", true),
        ("all hold not cars 1 16", "", false),
        ("all hold not checkpoint 1", "", true),
        ("all hold checkpoint 1", "", false),
        ("all hold after 1", "", true),
        ("all hold after 60", "", false),
        ("all hold before 60", "", true),
        ("all hold before 0.5", "", false),
        ("all hold beat 60 1", "", true),
        ("all hold not beat 60 1", "", false),
        ("any hold checkpoint 1 cars 1 16", "", true),
        ("all hold checkpoint 1 cars 1 16", "", false),
    ] {
        for fit in ["", "in square 0 0 "] {
            let Some(got) = through(rule, more, fit) else { return };
            println!("{fit}{rule}: {}", if got { "through" } else { "stopped" });
            assert_eq!(got, opens, "{fit}{rule}");
        }
    }
}

/// A car that stands in the way keeps the gate open, is not moved by it, and the gate shuts as soon as it is gone. After
/// a restart the gate is shut again.
#[test]
fn nobody_is_caught_in_a_gate() {
    for kind in ["slide", "roll", "iris"] {
        // Open for the first 3 s only.
        let Some(mut y) = Yard::new(1, &format!("gate 0 0 0 0 14 8 1 {kind} in square 0 0 opens 14 50 50 all hold before 3")) else { return };
        let first = at(&y.tick()[0]);
        let farthest = (0..700).map(|_| (at(&y.tick()[0]) - first).length()).fold(0.0, f32::max);
        println!("{kind}: the car in it moves by {farthest}");
        assert!(farthest < 0.1, "{kind}: {farthest}");
        assert_eq!(y.hub.lock().view().cars[0].closed & 1, 0, "{kind}: open for the car in it");
        y.push(0, 25.0);
        (0..200).for_each(|_| drop(y.tick()));
        assert_eq!(y.hub.lock().view().cars[0].closed & 1, 1, "{kind}: shut behind it");
    }
}

const X: f32 = 528.0;

/// A straight road, and over it a tower of blocks with a tunnel; the height of the road.
struct Tower {
    file: Vec<u8>,
    course: Course,
    gate: Object,
}

fn tower(mood: &str, form: Form, gate: OwnGate) -> Tower {
    tower_and(mood, form, gate, "")
}

/// `more`: lines of the rules.
fn tower_and(mood: &str, form: Form, gate: OwnGate, more: &str) -> Tower {
    use tmf_editor::challenge::{Block as Stone, Dir, flags};
    let packs = tmf_paths::find_packs(None).unwrap();
    tmf_track3d::pieces::probe::set_packs(&packs);
    let cat = tmf_editor::catalog::BlockCatalog::load(&tmf_pak::PackSet::open(&packs).unwrap(), Some("Stadium")).unwrap();
    let mut map = tmf_editor::map::Map::new("Stadium", mood, "tower", "opentmf");
    for i in 0..14 {
        let name = if i == 0 { "StadiumRoadMainStartLine" } else if i == 13 { "StadiumRoadMainFinishLine" } else { "StadiumRoadMain" };
        map.place(&cat, Stone::new(name, [16, 1, 8 + i], Dir::North, flags::GROUND)).unwrap();
    }
    map.shape_roads(&cat);
    map.prepare_save(&cat);
    let (road, scale) = (9.3f32, 2.0f32);
    let block = GameBlock { environment: "Stadium".into(), name: "StadiumPlatformRoad".into(), variant: 0, ground: false };
    let whole = Shape::read(Arc::new(ModelFile::of_block(&block))).unwrap();
    let (width, height, under) = if form == Form::Round { (14.0, 14.0, 1.8) } else { (14.0, 9.0, 0.2) };
    // From the lowest edge of the block.
    let foot = whole.lo.y * scale + 0.3;
    let mut o = Opening { form, at: Vec3::Y * (foot / scale), width: width / scale, height: height / scale, length: 60.0, ..Default::default() };
    let s = Shape::read(Arc::new(ModelFile::of_cut(&Cut { block: block.clone(), openings: vec![o], ways: Vec::new() }))).unwrap();
    assert_eq!(s.missed, 0);
    o.gate = Some(OwnGate { at: s.through[0].seat(gate.seat, scale), ..gate });
    let models = vec![Arc::new(ModelFile::of_cut(&Cut { block: block.clone(), openings: vec![o], ways: Vec::new() })), Arc::new(ModelFile::of_block(&block))];
    let high = (whole.hi.y - whole.lo.y) * scale;
    let piece = |model: usize, y: f32| Piece { model, pose: Pose { position: Vec3::new(X, y, 530.0), rotation: Quat::IDENTITY, scale }, ground: Ground::Named };
    let y = road - under - foot;
    let pieces = Pieces { models, list: vec![piece(0, y), piece(1, y + high), piece(1, y + 2.0 * high)] };
    map.challenge.set_pieces(pack::write(&pieces).unwrap()).unwrap();
    let gates = doors::gates(&pieces);
    assert_eq!(gates.len(), 1);
    let text = format!("opentmf-mode 2\n{}\n{more}", gates[0]);
    map.challenge.set_mode_text(Some(&text)).unwrap();
    Tower { file: map.to_bytes().unwrap(), course: Course::parse(&text).unwrap(), gate: gates[0] }
}

fn own(kind: &str, seat: Seat, opens: Option<&str>) -> OwnGate {
    let kind = GateKind::ALL.into_iter().find(|k| k.word() == kind).unwrap();
    let opens = opens.map(|t| tmf_modes::doorway::Opens::parse(&mut t.split(' ').skip(1)).unwrap());
    OwnGate { kind, seat, at: 0.0, channel: 1, opens }
}

struct File(std::path::PathBuf);

impl File {
    fn new(name: &str, bytes: &[u8]) -> File {
        let path = std::env::temp_dir().join(format!("tmf-tower-{}-{name}.Challenge.Gbx", std::process::id()));
        std::fs::write(&path, bytes).unwrap();
        File(path)
    }
}

impl Drop for File {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// From the block to the race: the gate stands in the tunnel, stops the car there or opens before it.
#[test]
fn a_real_car_drives_through_the_gate_of_a_tower() {
    let Some((packs, _)) = data() else { return };
    tmf_track3d::pieces::physics::install();
    for (form, kind) in [(Form::Round, "iris"), (Form::Arch, "slide"), (Form::Square, "roll")] {
        let mut stood = Vec::new();
        for seat in Seat::ALL {
            for open in [false, true] {
                let t = tower("Day", form, own(kind, seat, open.then_some(FOR_CARS)));
                let file = File::new(&format!("{kind}-{seat:?}-{open}"), &t.file);
                let mut y = Yard::with(1, &t.course, |_| ForeverSimulation::open(&packs, &file.0, Mode::Live).unwrap());
                y.gas(0, true);
                let door = t.gate.spot().ground[2];
                let far = (0..1500).map(|_| at(&y.tick()[0]).z).fold(f32::MIN, f32::max);
                println!("{form:?} {kind} {seat:?}: gate at {door}, {} the car comes to {far}", if open { "open," } else { "shut," });
                assert!(if open { far > door + 60.0 } else { (door - 5.0..door).contains(&far) }, "{form:?} {seat:?} {open}: {far}, gate at {door}");
                if !open {
                    stood.push(door);
                }
            }
        }
        assert!(stood[0] + 5.0 < stood[1] && stood[1] + 5.0 < stood[2], "front, middle and back: {stood:?}");
    }
}

/// `TMF_SHOTS=<folder>`: writes a track for two computers and a server, or a split screen (`TMF_DRIVE`, `TMF_PARTLOG`).
#[test]
#[ignore = "needs the installed game and TMF_SHOTS"]
fn a_track_for_two() {
    let gate = own("iris", Seat::Front, Some("opens 14 60 10 all hold speed 60 1000"));
    let y = 9.36;
    let more = format!("tower 548 {y} 400 270 50 120 10 slow off 2\ncube {X} {y} 600 0 22 70 3\nswitch {X} {y} 622 0 16 12 2 all latch cars 1 16\n");
    let t = tower_and("Day", Form::Round, gate, &more);
    let folder = std::path::PathBuf::from(std::env::var("TMF_SHOTS").expect("TMF_SHOTS"));
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("zwei.Challenge.Gbx"), &t.file).unwrap();
}

/// `TMF_SHOTS=<folder>`: a track that asks for as much as one can: 63 gates of all kinds and 48 m, no two alike, and 64
/// pressure plates of 200 m. In the renderer, and as a file for the game.
#[test]
#[ignore = "needs a GPU, the installed game and TMF_SHOTS"]
fn a_track_that_asks_for_too_much() {
    let gates = machines::crowd(&["slide", "roll", "iris"], &[None, Some("square"), Some("arch"), Some("round")], 48.0, 48.0, 0.05);
    let gates = gates.lines().take(63).fold(String::new(), |t, l| t + l + "\n");
    let plates: String = (0..64).map(|i| format!("plate {} 9.4 {} 0 {} 200 3 hold {}\n", 90 * (i % 8), 90 * (i / 8), 200.0 - 0.1 * i as f32, 1 + i % 4)).collect();
    let t = tower_and("Day", Form::Round, own("iris", Seat::Front, Some(FOR_CARS)), &(gates + &plates));
    let folder = std::path::PathBuf::from(std::env::var("TMF_SHOTS").expect("TMF_SHOTS"));
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("viel.Challenge.Gbx"), &t.file).unwrap();
    crate::experiment::begin_race::<&str>(&Default::default(), &["machines"], &Default::default(), tmf_mp::game::Play::Alone);
    let file = File::new("viel", &t.file);
    let mut stage = Stage::new(&file.0);
    let course = Arc::new(t.course);
    let (gates, most) = (course.objects.iter().filter(|o| matches!(o, Object::Gate { .. })).count(), stage.scene.dynamic_room());
    assert_eq!(gates, 64);
    for shut in [1.0f32, 0.5] {
        let mut machines = machines::Machines::new(&course, true, true);
        machines.show(&[shut; 64]);
        let signs = Some(coop::Signs::new(&course, None));
        let view = View { cars: vec![tmf_modes::CarView::default()], ..Default::default() };
        let mut modes = Modes::new(vec![(&machines::MODE, Box::new(machines::Moving { machines, signs }))], Arc::new(Still(Mutex::new(view))), 0, 1, &course, true);
        if shut == 1.0 {
            modes.load_shapes(&mut stage.scene);
            println!("room before {} MB, after {} MB", most >> 20, stage.scene.dynamic_room() >> 20);
            assert!(stage.scene.dynamic_room() > 40 << 20, "others need some too");
        } else {
            stage.scene.clear_dynamic_meshes();
            modes.load_shapes(&mut stage.scene);
        }
        let car = CarState::default();
        let mut out = vec![Vec::new()];
        modes.frame(Instant::now(), 1.0, &[&car], &mut out);
        let camera = tmf_render::Camera::look_at(Vec3::new(210.0, 90.0, -160.0), Vec3::new(210.0, 10.0, 200.0), 1.15, 1600.0 / 900.0, 0.1, 5000.0);
        stage.save(&format!("viel-{}", if shut == 1.0 { "zu" } else { "halb" }), &camera, &out[0], None);
    }
}

/// `TMF_SHOTS=<folder>`: the tower with every gate shut, half open and open, by day and by night.
#[test]
#[ignore = "needs a GPU, the installed game and TMF_SHOTS"]
fn pictures_of_gates_in_a_tower() {
    crate::experiment::begin_race::<&str>(&Default::default(), &["machines"], &Default::default(), tmf_mp::game::Play::Alone);
    let only = std::env::var("TMF_SHOT_ONLY").unwrap_or_default();
    for (name, mood, form, kind, seat, opens) in [
        ("rund-tag", "Day", Form::Round, "iris", Seat::Front, FOR_CARS),
        ("rund-nacht", "Night", Form::Round, "iris", Seat::Front, FOR_CARS),
        ("bogen-tag", "Day", Form::Arch, "slide", Seat::Front, "opens 14 50 10 all hold speed 150 1000"),
        ("eckig-tag", "Day", Form::Square, "roll", Seat::Front, FOR_CARS),
        ("rund-mitte-tag", "Day", Form::Round, "iris", Seat::Middle, FOR_CARS),
        ("bogen-iris-tag", "Day", Form::Arch, "iris", Seat::Front, FOR_CARS),
    ] {
        if !only.split(',').any(|w| name.starts_with(w)) {
            continue;
        }
        let t = tower(mood, form, own(kind, seat, Some(opens)));
        let file = File::new(name, &t.file);
        let mut stage = Stage::new(&file.0);
        let (car, faces) = stage.start_car();
        let start = Vec3::from_array(car.car.position);
        let door = Vec3::from_array(t.gate.spot().ground).with_y(start.y);
        let course = Arc::new(t.course);
        for (word, shut) in [("zu", 1.0f32), ("halb", 0.5), ("offen", 0.0)] {
            let mut machines = machines::Machines::new(&course, true, true);
            machines.show(&[shut]);
            let closed = if shut < 0.6 { 0 } else { u64::MAX };
            let view = View { cars: vec![tmf_modes::CarView { closed, ..Default::default() }], ..Default::default() };
            let signs = Some(coop::Signs::new(&course, Some(&faces)));
            let mut modes = Modes::new(vec![(&machines::MODE, Box::new(machines::Moving { machines, signs }))], Arc::new(Still(Mutex::new(view))), 0, 1, &course, true);
            modes.load_shapes(&mut stage.scene);
            for (place, ahead, from, to) in [("fahrer", 45.0, Vec3::new(0.0, 2.6, -8.0), Vec3::new(0.0, 2.4, 8.0)), ("nah", 14.0, Vec3::new(-2.5, 1.8, -7.0), Vec3::new(1.0, 3.0, 8.0))] {
                let mut shown = car.clone();
                let stand = door - Vec3::Z * ahead;
                (shown.car.position, shown.car.rotation) = (stand.to_array(), Quat::IDENTITY.to_array());
                let mut out = vec![Vec::new()];
                crate::split::push_car(stage.gpu.car.as_ref(), &shown, false, &mut out[0]);
                modes.frame(Instant::now(), 1.0, &[&shown.car], &mut out);
                let camera = tmf_render::Camera::look_at(stand + from, stand + to, 1.15, 1600.0 / 900.0, 0.1, 5000.0);
                stage.save(&format!("{name}-{word}-{place}"), &camera, &out[0], None);
            }
        }
    }
}
