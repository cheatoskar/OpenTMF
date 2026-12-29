//! Gates and lifts with a real car: on a made-up level ground, and as pictures on a track of the game. The replay is
//! `TMF_REPLAY` or that of `testdata`; without it the drives are skipped with a notice.

use std::path::PathBuf;
use std::sync::Mutex;

use glam::{Quat, Vec3};
use tmf_physics::ForeverSimulation;
use tmf_physics::static_mesh::{StaticMesh, with_static_mesh};
use tmf_modes::items::Walls;
use tmf_scene::{CarMotion, Input, InputAction, Mode, SimSnapshot, Simulation};

use super::portal::sim::{Shared, lock};
use super::shots::Stage;
use super::tests::Still;
use super::*;

pub(super) fn data() -> Option<(PathBuf, PathBuf)> {
    let packs = tmf_paths::find_packs(None).unwrap_or_default();
    let replay = std::env::var_os("TMF_REPLAY").map(PathBuf::from).unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/C15-Speed_4869.Replay.Gbx"));
    let there = tmf_paths::is_packs_dir(&packs) && replay.is_file();
    if !there {
        eprintln!("SKIPPED: packs or replay missing");
    }
    there.then_some((packs, replay))
}

/// Cars beside each other on level asphalt, 6 m apart, looking along +Z, with the machines of a course as in a race.
pub(super) struct Yard {
    pub(super) sims: Vec<Box<dyn Simulation>>,
    pub(super) hub: Arc<Hub>,
    portals: Shared,
}

impl Yard {
    pub(super) fn new(cars: usize, course: &str) -> Option<Yard> {
        let (packs, replay) = data()?;
        let course = Course::parse(&format!("opentmf-mode 2\n{course}")).unwrap();
        Some(Yard::with(cars, &course, |k| {
            let mut mesh = StaticMesh { start_position: [6.0 * k as f32, 0.3, 0.0], start_axes: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]], ..Default::default() };
            mesh.positions = vec![[-600.0, 0.0, -600.0], [600.0, 0.0, -600.0], [600.0, 0.0, 600.0], [-600.0, 0.0, 600.0]];
            (mesh.triangles, mesh.surfaces, mesh.chunk_ends) = (vec![[0, 2, 1], [0, 3, 2]], vec![16, 16], vec![2]);
            with_static_mesh(&mesh, || ForeverSimulation::open(&packs, &replay, Mode::Live)).unwrap()
        }))
    }

    pub(super) fn with(cars: usize, course: &Course, open: impl Fn(usize) -> ForeverSimulation) -> Yard {
        let mut boxes = tmf_modes::coop::gate_boxes(&course.objects);
        boxes.extend(devices::walls(course));
        let gates = Arc::new(Blocks::new(boxes.into_iter().map(|g| Block { center: g.center, forward: g.forward, up: [0.0, 1.0, 0.0], half: g.half }).collect(), cars));
        let alone = !course.gates_need_help();
        let mut game = Game::new(cars, 1);
        if !alone {
            game = game.with_coop(&course.objects);
        }
        let hub = Hub::new(game.with_machines(&course.objects, alone));
        let portals = Shared::default();
        hub.portals(&portals);
        let trail = machines::Machines::new(course, true, true).trail(cars);
        let mut open = |k: usize| {
            let mut sim = open(k);
            // The start holds the car.
            sim.step(20).unwrap();
            Box::new(sim) as Box<dyn Simulation>
        };
        let first = open(0);
        let others: Vec<_> = (1..cars).map(&mut open).collect();
        let (first, others) = crate::modes::collision::join(first, others, &gates);
        let sims = std::iter::once(first).chain(others).zip(devices::beside_all(course, cars, Some(&portals), None)).enumerate().map(|(k, (sim, (devices, _)))| {
            let works = machines::Works::new(course, true, true, &trail, k).map(|w| Box::new(w) as Box<dyn Beside>);
            Box::new(ModeSim::new(sim, hub.clone(), gates.clone(), k, k).with(works.into_iter().chain([devices]).collect())) as Box<dyn Simulation>
        });
        Yard { sims: sims.collect(), hub, portals }
    }

    pub(super) fn gas(&mut self, k: usize, pressed: bool) {
        self.sims[k].push_input(Input::Switch { action: InputAction::Accelerate, pressed }).unwrap();
    }

    pub(super) fn push(&mut self, k: usize, velocity: f32) {
        let m = self.sims[k].motion().unwrap();
        self.sims[k].set_motion(&CarMotion { velocity: [0.0, 0.0, velocity], ..m }).unwrap();
    }

    pub(super) fn tick(&mut self) -> Vec<SimSnapshot> {
        std::thread::scope(|s| {
            let all: Vec<_> = self.sims.iter_mut().map(|sim| s.spawn(move || sim.step(1).unwrap())).collect();
            all.into_iter().map(|h| h.join().unwrap()).collect()
        })
    }
}

pub(super) fn at(s: &SimSnapshot) -> Vec3 {
    s.car.position.into()
}

/// How far a car comes in 4 s that is let go with 30 m/s and gas, and the slowest it was behind `z`.
pub(super) fn run_at(course: &str, start: f32) -> Option<f32> {
    let mut y = Yard::new(1, course)?;
    // Until the gates have closed.
    (0..120).for_each(|_| drop(y.tick()));
    y.gas(0, true);
    y.push(0, start);
    Some((0..400).map(|_| at(&y.tick()[0]).z).fold(f32::MIN, f32::max))
}

/// Alone: a gate that is shut stops the car, an open one lets it through.
#[test]
fn a_shut_gate_stops_a_real_car_and_an_open_one_does_not() {
    for kind in ["slide", "roll", "iris"] {
        let shut = format!("gate 0 0 60 0 14 8 1 {kind}");
        let Some(z) = run_at(&shut, 30.0) else { return };
        println!("{kind}: shut, the car comes to {z}");
        assert!((55.0..60.0).contains(&z), "{kind}: its middle comes to {z}");
        let open = run_at(&format!("{shut}\nswitch 0 0 0 0 8 8 1 all hold not on 9"), 30.0).unwrap();
        println!("{kind}: open, the car comes to {open}");
        assert!(open > 100.0, "{kind}: open, and it comes to {open}");
        // Without the gate it is as fast: nothing of the frame is in the way.
        let free = run_at("lift 90 0 0 0 8 8 0 5 0 5 beat 9 9", 30.0).unwrap();
        assert!((free - open).abs() < 0.01, "{kind}: {free} without a gate, {open} with an open one");
    }
}

/// Half open is half free: a gate that rolls up is still too low for the car in one tick and high enough some later.
#[test]
fn a_car_gets_through_as_soon_as_there_is_room() {
    // The gate opens when the car is faster than 60 km/h on the area before it.
    let far = |from: f32| {
        let course = format!("gate 0 0 100 0 14 8 1 roll\nswitch 0 0 {from} 0 14 4 1 all latch speed 60 1000");
        run_at(&course, 40.0)
    };
    let Some(early) = far(20.0) else { return };
    let late = far(94.0).unwrap();
    println!("switch 80 m before the gate: {early}, 6 m before it: {late}");
    assert!(early > 130.0, "{early}");
    assert!(late < early - 15.0, "it has to wait: {late}");
}

#[test]
fn a_lift_takes_a_real_car_up_and_the_other_one_not() {
    let Some(mut y) = Yard::new(2, "lift 0 0 0 0 5.5 12 0 8 0 6 on 1\nswitch 0 0 0 0 8 8 1 all hold after 1") else { return };
    let mut on_wheels = 0;
    let first: Vec<Vec3> = y.tick().iter().map(at).collect();
    let mut last = Vec::new();
    for _ in 0..500 {
        last = y.tick();
        on_wheels += u32::from(last[0].car.wheel_contact == [true; 4]);
    }
    let up = at(&last[0]) - first[0];
    println!("lifted by {up}, {on_wheels} of 500 ticks on all wheels; the other one {}", at(&last[1]) - first[1]);
    assert!((up.y - 8.0).abs() < 0.2 && up.x.abs() < 0.2 && up.z.abs() < 0.2, "{up}");
    assert!(on_wheels > 480);
    assert!((at(&last[1]) - first[1]).length() < 0.2, "the car beside it stays below");
    assert_eq!(y.hub.lock().view().lifts, 1);
}

/// From standing and at speed: up by what it adds, and on with the speed the car had.
#[test]
fn a_jump_plate_throws_a_real_car() {
    for (v, z) in [(0.0, 0.0), (40.0, 60.0)] {
        let Some(mut y) = Yard::new(1, &format!("jump 0 0 {z} 0 8 4 0 14 5")) else { return };
        let ground = at(&y.sims[0].snapshot().unwrap()).y;
        y.push(0, v);
        let first = y.sims[0].snapshot().unwrap();
        let all: Vec<SimSnapshot> = std::iter::once(first).chain((0..350).map(|_| y.tick().remove(0))).collect();
        let high = all.iter().map(|s| at(s).y).fold(f32::MIN, f32::max) - ground;
        let faster = all.windows(2).map(|w| w[1].car.linear_velocity[2] - w[0].car.linear_velocity[2]).fold(0.0, f32::max);
        println!("from {v} m/s: {high} m high, {faster} m/s faster in one tick");
        // 14 m/s against the 25 m/s2 of the game.
        assert!((2.8..4.6).contains(&high), "{high}");
        assert!((4.0..6.0).contains(&faster), "{faster}");
    }
}

/// How fast a car falls that is let go in the air (m/s²).
fn fall(course: &str) -> Option<Vec3> {
    let mut y = Yard::new(1, course)?;
    let m = y.sims[0].motion().unwrap();
    y.sims[0].set_motion(&CarMotion { position: [0.0, 40.0, 0.0], velocity: [0.0; 3], angular_velocity: [0.0; 3], ..m }).unwrap();
    let speeds: Vec<Vec3> = (0..40).map(|_| y.tick()[0].car.linear_velocity.into()).collect();
    Some((speeds[39] - speeds[9]) / 0.3)
}

#[test]
fn a_real_car_falls_as_the_track_says() {
    // A track with a plate only.
    let Some(usual) = fall("jump 90 0 0 0 8 8 0 9 0") else { return };
    let [none, half, twice, side, up] = ["0 0", "0.5 0", "2 0", "1 90", "1 180"].map(|g| fall(&format!("gravity 0 0 0 0 all {g}")).unwrap());
    println!("usual {usual}, none {none}, half {half}, twice {twice}, sideways {side}, up {up}");
    // The air holds it with 1 m/s2 and a third of its speed.
    let g = Vec3::Y * tmf_modes::pull::AIR;
    for (now, want, speed) in [(usual, -g, 6.0), (none, Vec3::ZERO, 0.3), (half, -0.5 * g, 3.0), (twice, -2.0 * g, 12.0), (side, Vec3::Z * g.y, 6.0), (up, g, 6.0)] {
        assert!((now - want).length() < 1.6 + 0.34 * speed, "{now}, wanted {want}");
    }
    // On its wheels the same share is taken off: what is left at a tenth still holds it down, and it stands still.
    for (course, high) in [("gravity 0 0 0 0 all 0.1 0", 0.3), ("gravity 0 0 0 0 all 3 0", 0.05)] {
        let mut y = Yard::new(1, course).unwrap();
        let from = at(&y.tick()[0]);
        let last = (0..400).map(|_| at(&y.tick()[0])).last().unwrap();
        println!("{course}: standing it moves by {}", last - from);
        assert!((last - from).with_y(0.0).length() < 0.2 && last.y - from.y < high && last.y > from.y - 0.4, "{last} {from}");
    }
    // A zone holds only in it.
    let zone = fall("gravity 0 0 0 0 20 20 60 0 0\ngravity 90 0 0 0 20 20 60 3 0").unwrap();
    assert!((zone - none).length() < 1e-3, "{zone}");
}

/// The cube goes with the car, slows it, and both computers and seats see it at the same place.
#[test]
fn a_real_car_pushes_a_cube_onto_a_switch() {
    let course = "cube 0 0 40 0 20 70 3\nswitch 0 0 60 0 12 12 1 all latch cars 1 16\ngate 40 0 90 0 14 8 1 slide";
    let drive = |cars: usize, course: &str| {
        let mut y = Yard::new(cars, course)?;
        y.gas(0, true);
        let mut open = None;
        let mut last = Vec::new();
        for t in 0..900 {
            last = y.tick();
            if y.hub.lock().view().on & 2 != 0 && open.is_none() {
                open = Some((t, at(&last[0]).z));
            }
        }
        Some((open, last.iter().map(|s| (at(s), Vec3::from_array(s.car.linear_velocity))).collect::<Vec<_>>()))
    };
    let Some((open, cars)) = drive(1, course) else { return };
    let (free, _) = drive(1, "cube 90 0 40 0 20 70 3").unwrap().1[0];
    println!("switch on at {open:?}; the car stands at {:?}, without the cube it is at {free}", cars[0]);
    let (_, z) = open.expect("the cube reaches the switch");
    assert!(z < 60.0, "by the cube, not by the car: {z}");
    // The field ends at 75, the cube is 3 m long and the car stands behind it.
    assert!((65.0..73.0).contains(&cars[0].0.z) && free.z > 100.0, "{:?}", cars[0]);
    let (again, two) = drive(2, course).unwrap();
    assert_eq!(again.map(|a| a.0), open.map(|a| a.0), "the same with a second car beside it");
    assert!((two[0].0 - cars[0].0).length() < 0.05, "{} {}", two[0].0, cars[0].0);
}

/// A recording holds the cars only; the cubes are computed again from them.
#[test]
fn a_replay_finds_the_cube_where_it_was() {
    let text = "cube 0 0 40 0 20 200 3";
    let Some(mut y) = Yard::new(1, text) else { return };
    let course = Course::parse(&format!("opentmf-mode 2\n{text}")).unwrap();
    let foot = |s: &tmf_modes::cubes::State| Vec3::from_array(tmf_modes::cubes::Yard::new(&course.objects).unwrap().foot(s));
    y.gas(0, true);
    let (mut rows, mut real) = (Vec::new(), Vec::new());
    for _ in 0..700 {
        let snap = y.tick().remove(0);
        rows.extend(crate::mod_tape::pack(&crate::sim_thread::Frame { snap, ..Default::default() }, Default::default()));
        real.push(foot(&y.hub.lock().cubes().unwrap()[0]));
    }
    let part = tmf_modes::run::Part { start: 0, rows };
    let player = tmf_modes::run::Player { parts: vec![part], ..Default::default() };
    let run = tmf_modes::run::Run { words: crate::mod_tape::WORDS, players: vec![player], ..Default::default() };
    for slot in [10u32, 400, 550, 699] {
        let (is, was) = (devices::filmed(&course, &run, slot)[0], real[slot as usize]);
        println!("slot {slot}: {is}, in the race {was}");
        assert!((is - was).length() < 0.5, "{is} {was}");
    }
    assert!(real[699].z > 60.0, "{}", real[699]);
}

/// On a split screen: one player has the portals, the other one pushes. The replay finds it there too.
#[test]
fn a_real_car_pushes_a_cube_through_the_portals_of_a_player() {
    use tmf_modes::portals::{Change, Gate};
    let text = "cube 0 0 40 0 20 20 3\ncube 210 0 0 0 20 12 3 empty";
    let Some(mut y) = Yard::new(2, text) else { return };
    let course = Course::parse(&format!("opentmf-mode 2\n{text}")).unwrap();
    let yard = tmf_modes::cubes::Yard::new(&course.objects).unwrap();
    let up = [0.0, 1.0, 0.0];
    let pair = [Gate::new([0.0, 3.0, 50.0], [0.0, 0.0, -1.0], up).unwrap(), Gate::new([200.0, 3.0, 0.0], [1.0, 0.0, 0.0], up).unwrap()];
    let placed = [0u8, 1].map(|slot| Change { owner: 1, slot, tick: u32::from(slot) + 1, gate: Some(pair[usize::from(slot)]) });
    y.gas(0, true);
    let (mut rows, mut real) = (vec![Vec::new(); 2], Vec::new());
    for t in 0..700 {
        if t == 50 {
            placed.iter().for_each(|c| lock(&y.portals).apply(c, None));
        }
        for (snap, rows) in y.tick().into_iter().zip(&mut rows) {
            rows.extend(crate::mod_tape::pack(&crate::sim_thread::Frame { snap, ..Default::default() }, Default::default()));
        }
        real.push(y.hub.lock().cubes().unwrap()[0]);
    }
    let last = real[699];
    println!("the cube stands at {:?}", yard.foot(&last));
    assert!(real[0].field == 0 && last.field == 1 && last.speed == [0; 2], "{last:?}");
    let player = |rows| tmf_modes::run::Player { parts: vec![tmf_modes::run::Part { start: 0, rows }], ..Default::default() };
    let run = tmf_modes::run::Run { words: crate::mod_tape::WORDS, players: rows.into_iter().map(player).collect(), gates: placed.map(|c| (50, c)).to_vec(), ..Default::default() };
    let film = devices::filmed(&course, &run, 699)[0];
    assert!((film - Vec3::from_array(yard.foot(&last))).length() < 0.5, "{film}");
}

#[test]
fn a_tower_pushes_or_slows_a_real_car_and_is_switched_off() {
    let past = |course: &str| {
        let mut y = Yard::new(1, course)?;
        (0..160).for_each(|_| drop(y.tick()));
        y.gas(0, true);
        y.push(0, 25.0);
        let all: Vec<_> = (0..180).map(|_| y.tick().remove(0)).collect();
        let slow = all.iter().map(|s| Vec3::from_array(s.car.linear_velocity).length()).fold(f32::MAX, f32::min);
        Some((at(all.last().unwrap()), slow))
    };
    let Some((free, _)) = past("jump 90 0 0 0 8 8 0 9 0") else { return };
    let (pushed, _) = past("tower -15 0 40 0 60 360 14 push").unwrap();
    let (slowed, slow) = past("tower -15 0 40 0 60 360 14 slow").unwrap();
    let (off, _) = past("tower -15 0 40 0 60 360 14 push off 1\nswitch 0 0 0 0 9 9 1 all latch cars 1 16").unwrap();
    println!("free {free}, pushed {pushed}, slowed {slowed} (slowest {slow}), switched off {off}");
    assert!((pushed - free).length() > 3.0, "{pushed} {free}");
    assert!(slowed.z < free.z - 5.0 && slow >= 7.9, "{slowed} {slow}");
    assert!((off - free).length() < 0.01, "{off} {free}");
}

/// How far a hit moves a car that stands, crawls or races, against the same drive without a tower (m), and by how much it
/// changes the velocity at most (m/s).
fn hit(tower: &str, speed: f32) -> Option<(f32, f32)> {
    let drive = |course: &str| {
        let mut y = Yard::new(1, course)?;
        (0..160).for_each(|_| drop(y.tick()));
        if speed > 0.0 {
            y.gas(0, speed > 10.0);
            y.push(0, speed);
        }
        Some((0..200).map(|_| y.tick().remove(0)).map(|s| (at(&s), Vec3::from_array(s.car.linear_velocity))).collect::<Vec<_>>())
    };
    let (free, hit) = (drive("jump 90 0 0 0 8 8 0 9 0")?, drive(tower)?);
    println!("height {} {:.2} -> {:.2}, first change at {:?}", free[0].0.y, free[199].0, hit[199].0, free.iter().zip(&hit).position(|(a, b)| a.1 != b.1));
    let change = free.iter().zip(&hit).map(|(a, b)| (a.1 - b.1).length()).fold(0.0, f32::max);
    Some(((free[199].0 - hit[199].0).length(), change))
}

#[test]
fn the_third_hit_puts_a_real_car_back() {
    let drive = |what: &str| {
        let text = format!("tower -25 0 0 0 90 360 14 {what}");
        let mut y = Yard::new(1, &text)?;
        let mut rows = Vec::new();
        let all: Vec<_> = (0..700)
            .map(|_| {
                let snap = y.tick().remove(0);
                let p = at(&snap);
                rows.extend(crate::mod_tape::pack(&crate::sim_thread::Frame { snap, ..Default::default() }, Default::default()));
                p
            })
            .collect();
        let player = tmf_modes::run::Player { parts: vec![tmf_modes::run::Part { start: 0, rows }], ..Default::default() };
        let run = tmf_modes::run::Run { words: crate::mod_tape::WORDS, players: vec![player], ..Default::default() };
        let course = Course::parse(&format!("opentmf-mode 2\n{text}")).unwrap();
        let film = devices::filmed_hit(&course, &run, 699).unwrap();
        assert_eq!((film.number, film.count), (3, 3), "the same in the replay");
        // Before slowing counted the car drove on after such a hit.
        let mut old = run.clone();
        let (words, part) = (old.words, &mut old.players[0].parts[0]);
        let last = part.rows.len() / words - 1;
        let third = (0..=last as u32).find(|s| devices::filmed_hit(&course, &run, *s).is_some_and(|h| h.number == 3)).unwrap() as usize;
        let shift = |row: &mut [u32]| {
            let (mut f, pedals) = crate::mod_tape::unpack(row, 0, &Default::default());
            f.snap.car.position[2] += 9.0;
            f.snap.respawn_count = 0;
            row.copy_from_slice(&crate::mod_tape::pack(&f, pedals));
        };
        part.rows.chunks_exact_mut(words).skip(third - 5).for_each(shift);
        let film = devices::filmed_hit(&course, &old, third as u32 + 3).unwrap();
        assert_eq!((film.number, film.count), (3, 0), "as it looked then");
        println!("{what}: {:?}", all.iter().step_by(40).map(|p| p.x).collect::<Vec<_>>());
        Some(all.windows(2).position(|w| w[0].distance(all[0]) > 0.5 && w[1].distance(all[0]) < 0.2))
    };
    let Some(push) = drive("push") else { return };
    println!("back after {push:?}");
    // 150 ticks spared, 70 aiming, 150 between two.
    assert!(push.is_some_and(|t| (640..680).contains(&t)), "{push:?}");
    // One that slows does not move a car that stands: it is out, and at its start already.
    assert_eq!(drive("slow"), Some(None));
}

/// One hit of a tower that slows, against the same drive without: `before` is what the same strength took before it was
/// made stronger.
#[test]
fn what_a_hit_of_a_slowing_tower_costs() {
    use tmf_modes::towers::BRAKES;
    for speed in [12.0, 15.0, 20.0, 30.0, 40.0, 50.0f32] {
        let drive = |strength: Option<f32>| {
            // In its sight long enough for one hit and not for two, while the car gains speed.
            let range = 0.5 * speed + 10.0;
            let tower = strength.map_or("jump 90 0 0 0 8 8 0 9 0".to_string(), |s| format!("tower -4 0 {} 0 {range} 360 {s} slow", range + 5.0));
            let mut y = Yard::new(1, &tower)?;
            (0..160).for_each(|_| drop(y.tick()));
            y.gas(0, true);
            y.push(0, speed);
            Some((0..600).map(|_| y.tick().remove(0)).map(|s| (at(&s).z, 3.6 * Vec3::from_array(s.car.linear_velocity).length())).collect::<Vec<_>>())
        };
        let Some(free) = drive(None) else { return };
        let [before, now] = [14.0 / BRAKES, 14.0].map(|s| {
            let way = drive(Some(s)).unwrap();
            let end = way.last().unwrap().0;
            let lost = way.len() - 1 - free.iter().position(|p| p.0 >= end).unwrap();
            let least = way.iter().zip(&free).map(|(a, b)| a.1 - b.1).fold(0.0, f32::min);
            (lost as f32 / 100.0, least)
        });
        println!("COST at {:.0} km/h: before {:.0} km/h and {:.2} s, now {:.0} km/h and {:.2} s", 3.6 * speed, before.1, before.0, now.1, now.0);
        assert!(now.0 >= before.0 && now.1 < -5.0, "{before:?} {now:?}");
    }
}

#[test]
fn a_standing_a_slow_and_a_fast_car_feel_a_hit() {
    let mut missed = Vec::new();
    for (what, strength) in [("push", 14), ("push", 40), ("slow", 14)] {
        for speed in [0.0, 5.0, 15.0, 40.0] {
            for (place, x, z) in [("side", -25, speed as i32), ("ahead", 0, 45 + speed as i32)] {
                let Some((way, change)) = hit(&format!("tower {x} 0 {z} 0 90 360 {strength} {what}"), speed) else { return };
                println!("{what} {strength} from {place} at {speed} m/s: {way:.2} m, {change:.2} m/s");
                // At least a car's width. One that slows leaves a car alone that is slower than 8 m/s.
                let felt = if what == "slow" && speed < 8.0 { way == 0.0 && change == 0.0 } else { way > 2.0 && change > 0.6 * strength as f32 };
                if !felt {
                    missed.push((what, strength, place, speed, way, change));
                }
            }
        }
    }
    assert!(missed.is_empty(), "{missed:?}");
}

/// `TMF_SHOTS=<folder>`, `TMF_SHOT_TRACK=<replay or track>`, `TMF_SHOT_ONLY=<beginnings>`.
#[test]
#[ignore = "needs a GPU, the installed game, TMF_SHOTS and TMF_SHOT_TRACK"]
fn pictures_of_gates_and_lifts() {
    crate::experiment::begin_race::<&str>(&Default::default(), &["machines"], &Default::default(), tmf_mp::game::Play::Alone);
    let mut stage = Stage::new(Path::new(&std::env::var_os("TMF_SHOT_TRACK").expect("TMF_SHOT_TRACK is not set")));
    let ahead: f32 = std::env::var("TMF_SHOT_AHEAD").ok().and_then(|v| v.parse().ok()).unwrap_or(40.0);
    let (car, faces) = stage.start_car();
    let (at, q) = (Vec3::from_array(car.car.position), Quat::from_array(car.car.rotation).normalize());
    let forward = (q * Vec3::Z).with_y(0.0).normalize();
    let heading = forward.x.atan2(forward.z).to_degrees().rem_euclid(360.0);
    let q = Quat::from_rotation_y(heading.to_radians());
    let road = |p: Vec3| {
        let (from, to) = (p + Vec3::Y * 3.0, p - Vec3::Y * 9.0);
        let (share, _) = faces.face(from.to_array(), to.to_array()).expect("road below");
        from + (to - from) * share
    };
    let ride = at.y - road(at).y;
    let ground = road(at + forward * ahead);
    let place = |x: f32, y: f32, z: f32| ground + q * Vec3::new(x, y, z);
    let line = |what: &str, p: Vec3, rest: &str| format!("{what} {} {} {} {heading} {rest}", p.x, p.y, p.z);
    let gate = |kind: &str| line("gate", ground, &format!("16 8 1 {kind}"));
    let eye = (place(-6.5, 3.2, -15.0), place(0.5, 3.6, 0.0));
    let lift_eye = (place(-15.0, 5.5, -15.0), place(0.0, 3.0, 1.0));
    let mut shots: Vec<(String, String, Vec<f32>, Option<Vec3>, (Vec3, Vec3))> = Vec::new();
    for kind in ["slide", "roll", "iris"] {
        for (word, shut) in [("zu", 1.0), ("halb", 0.5), ("offen", 0.0)] {
            shots.push((format!("tor-{kind}-{word}"), gate(kind), vec![shut], Some(place(2.5, 0.0, -7.0)), eye));
        }
        shots.push((format!("tor-{kind}-nah"), gate(kind), vec![0.35], None, (place(-3.0, 1.6, -6.5), place(-0.5, 3.0, 0.0))));
    }
    for (word, share) in [("unten", 0.0), ("halb", 0.5), ("oben", 1.0)] {
        shots.push((format!("plattform-hoch-{word}"), line("lift", ground, "12 12 0 8 0 6 on 1"), vec![share], Some(place(0.0, 0.04 + 8.0 * share, 0.0)), lift_eye));
    }
    let side = "lift";
    shots.push(("plattform-quer".into(), line(side, place(-14.0, 4.0, 0.0), "10 10 28 0 0 8 beat 5 5"), vec![0.35], Some(place(-14.0 + 28.0 * 0.35, 4.04, 0.0)), lift_eye));
    let rule = "16 8 1 all hold speed 200 1000";
    shots.push(("schalter-tempo".into(), format!("{}\n{}", line("switch", ground, rule), line("gate", place(0.0, 0.0, 22.0), "16 8 1 slide")), vec![0.4], Some(place(0.0, 0.0, -9.0)), (place(-3.0, 4.5, -18.0), place(0.0, 1.5, 6.0))));
    shots.push(("sprungplatte".into(), line("jump", ground, "10 7 0 14 6"), vec![], Some(place(0.0, 0.0, -8.0)), (place(-4.0, 4.5, -14.0), place(0.0, 0.5, 2.0))));
    let only = std::env::var("TMF_SHOT_ONLY").unwrap_or_default();
    for (name, course, pose, car_at, (from, to)) in shots.into_iter().filter(|s| only.split(',').any(|w| s.0.starts_with(w))) {
        let course = Arc::new(Course::parse(&format!("opentmf-mode 2\n{course}")).unwrap());
        let mut machines = machines::Machines::new(&course, true, true);
        machines.show(&pose);
        let first = pose.first().copied().unwrap_or_default();
        let open = first < 0.6;
        let view = View {
            cars: vec![tmf_modes::CarView { closed: if open { 0 } else { u64::MAX }, ..Default::default() }],
            on: if open { u64::MAX } else { 0 },
            lifts: u64::from(first > 0.0),
            ..Default::default()
        };
        let signs = Some(coop::Signs::new(&course, None));
        let mut modes = Modes::new(vec![(&machines::MODE, Box::new(machines::Moving { machines, signs }))], Arc::new(Still(Mutex::new(view))), 0, 1, &course, true);
        modes.load_shapes(&mut stage.scene);
        let mut out = vec![Vec::new()];
        let mut shown = car.clone();
        (shown.car.position, shown.car.rotation) = ((car_at.unwrap_or(place(0.0, 0.0, -60.0)) + Vec3::Y * ride).to_array(), q.to_array());
        crate::split::push_car(stage.gpu.car.as_ref(), &shown, false, &mut out[0]);
        modes.frame(Instant::now(), 1.0, &[&shown.car], &mut out);
        let camera = tmf_render::Camera::look_at(from, to, 1.1, 1600.0 / 900.0, 0.1, 5000.0);
        stage.save(&name, &camera, &out[0], None);
    }
}

/// Cubes, towers and zones as a driver sees them, by day and by night beside blocks of the game: `TMF_SHOTS=<folder>`.
#[test]
#[ignore = "needs a GPU, the installed game and TMF_SHOTS"]
fn pictures_of_cubes_towers_and_zones() {
    use tmf_editor::challenge::{Block as Stone, Dir, flags};
    crate::experiment::begin_race::<&str>(&Default::default(), &["machines"], &Default::default(), tmf_mp::game::Play::Alone);
    let packs = tmf_paths::find_packs(None).unwrap();
    let cat = tmf_editor::catalog::BlockCatalog::load(&tmf_pak::PackSet::open(&packs).unwrap(), Some("Stadium")).unwrap();
    for (word, mood) in [("tag", "Day"), ("nacht", "Night")] {
        let mut map = tmf_editor::map::Map::new("Stadium", mood, "devices", "opentmf");
        for i in 0..12 {
            let name = if i == 0 { "StadiumRoadMainStartLine" } else if i == 11 { "StadiumRoadMainFinishLine" } else { "StadiumRoadMain" };
            map.place(&cat, Stone::new(name, [16, 1, 8 + i], Dir::North, flags::GROUND)).unwrap();
        }
        for (name, at) in [("StadiumPlatformRoad", [18, 1, 13]), ("StadiumPlatformLoopStart", [14, 1, 15]), ("StadiumControlRoadGlass", [18, 1, 16])] {
            if map.place(&cat, Stone::new(name, at, Dir::North, flags::GROUND)).is_err() {
                map.place(&cat, Stone::new(name, at, Dir::North, 0)).unwrap();
            }
        }
        map.shape_roads(&cat);
        map.prepare_save(&cat);
        let file = std::env::temp_dir().join(format!("tmf-devices-{}-{word}.Challenge.Gbx", std::process::id()));
        std::fs::write(&file, map.to_bytes().unwrap()).unwrap();
        let mut stage = Stage::new(&file);
        let _ = std::fs::remove_file(&file);
        let (car, faces) = stage.start_car();
        let start = Vec3::from_array(car.car.position);
        let road = |x: f32, z: f32| {
            let (a, b) = ([x, start.y + 6.0, z], [x, start.y - 4.0, z]);
            faces.face(a, b).map_or(start.y, |(s, _)| a[1] - 10.0 * s)
        };
        let x = 528.0;
        let ride = start.y - road(start.x, start.z);
        // By the side of the road, 200 m from the start.
        let (tx, tz) = (x + 24.0, start.z + 200.0);
        let tower = |rest: &str| format!("tower {tx} {} {tz} 225 {rest}", road(tx, tz));
        let cube = format!("cube {x} {} {} 0 22 60 3", road(x, start.z + 110.0), start.z + 110.0);
        let zone = |rest: &str| format!("gravity {x} {} {} 0 {rest}", road(x, start.z + 180.0), start.z + 180.0);
        let shots: [(&str, String, u32, bool, f32); 14] = [
            ("turm-150m", tower("60 90 14 push"), 0, false, 50.0),
            ("turm-90m", tower("60 90 14 push"), 0, false, 110.0),
            ("turm-zielt", tower("60 90 14 push"), 55, false, 160.0),
            ("turm-trifft", tower("60 90 14 push"), 70, false, 160.0),
            ("turm-bremst-trifft", tower("60 90 14 slow"), 70, false, 160.0),
            ("turm-bremst", tower("60 90 14 slow"), 0, false, 135.0),
            ("turm-aus", tower("60 90 14 push off 1"), 0, true, 160.0),
            ("wuerfel-60m", cube.clone(), 0, false, 50.0),
            ("wuerfel-20m", cube.clone(), 0, false, 90.0),
            ("wuerfel-nah", cube, 0, false, 104.0),
            ("bereich-leicht", zone("32 64 24 0.3 0"), 0, false, 110.0),
            ("bereich-schwer", zone("32 64 24 2 0"), 0, false, 110.0),
            ("bereich-seitlich", zone("32 64 24 1 90"), 0, false, 110.0),
            ("bereich-innen", zone("32 64 24 0.3 0"), 0, false, 165.0),
        ];
        let only = std::env::var("TMF_SHOT_ONLY").unwrap_or_default();
        for (name, course, sees, off, ahead) in shots.into_iter().filter(|s| only.split(',').any(|w| s.0.starts_with(w))) {
            let course = Arc::new(Course::parse(&format!("opentmf-mode 2\n{course}")).unwrap());
            let face = devices::shown(&course, Some(faces.clone()), sees, off);
            let mut modes = Modes::new(vec![(&machines::MODE, face)], Arc::new(Still(Mutex::new(View { cars: vec![Default::default()], ..Default::default() }))), 0, 1, &course, true);
            modes.load_shapes(&mut stage.scene);
            let mut shown = car.clone();
            let at = Vec3::new(x, road(x, start.z + ahead) + ride, start.z + ahead);
            (shown.car.position, shown.car.rotation) = (at.to_array(), Quat::IDENTITY.to_array());
            let mut all = Vec::new();
            crate::split::push_car(stage.gpu.car.as_ref(), &shown, false, &mut all);
            // The head of the tower turns towards what it sees.
            let mut parts = Vec::new();
            for _ in 0..30 {
                parts = vec![Vec::new()];
                modes.frame(Instant::now(), 1.0, &[&shown.car], &mut parts);
            }
            all.extend(parts.remove(0));
            // As the usual camera of a race: behind and above the car.
            let camera = tmf_render::Camera::look_at(at + Vec3::new(0.0, 2.6, -8.0), at + Vec3::new(0.0, 1.2, 8.0), 1.15, 1600.0 / 900.0, 0.1, 5000.0);
            stage.save(&format!("{name}-{word}"), &camera, &all, modes.puffs());
        }
    }
}

/// Two tracks for measuring how fast the picture is, with as many of these parts as a track may have and without any:
/// `TMF_SHOTS=<folder>`.
#[test]
#[ignore = "needs the installed game and TMF_SHOTS"]
fn tracks_for_measuring() {
    use tmf_editor::challenge::{Block as Stone, Dir, flags};
    use tmf_track3d::pieces::{GameBlock, Ground, ModelFile, Piece, Pieces, Pose, cube::Cube, cut::{Cut, Form, Opening}, doors::{OwnGate, Seat, gates, suggested}, pack};
    use tmf_modes::doorway::Opens;
    let folder = PathBuf::from(std::env::var("TMF_SHOTS").expect("TMF_SHOTS"));
    std::fs::create_dir_all(&folder).unwrap();
    let packs = tmf_paths::find_packs(None).unwrap();
    let cat = tmf_editor::catalog::BlockCatalog::load(&tmf_pak::PackSet::open(&packs).unwrap(), Some("Stadium")).unwrap();
    for full in [false, true] {
        let mut map = tmf_editor::map::Map::new("Stadium", "Day", if full { "many" } else { "none" }, "opentmf");
        for i in 0..16 {
            let name = if i == 0 { "StadiumRoadMainStartLine" } else if i == 15 { "StadiumRoadMainFinishLine" } else { "StadiumRoadMain" };
            map.place(&cat, Stone::new(name, [16, 1, 8 + i], Dir::North, flags::GROUND)).unwrap();
        }
        map.shape_roads(&cat);
        map.prepare_save(&cat);
        if full {
            let (x, y, mut text) = (528.0, 9.36, String::from("opentmf-mode 2\n"));
            for i in 0..16 {
                let (side, z) = (if i % 2 == 0 { 1.0f32 } else { -1.0 }, 300.0 + 26.0 * i as f32);
                text += &format!("tower {} {y} {z} {} 60 90 14 {}\n", x + 24.0 * side, 180.0 + 45.0 * side, if i % 3 == 0 { "slow" } else { "push" });
                text += &format!("gravity {} {y} {z} 0 24 24 20 {} 0\n", x + 60.0 * side, 0.2 * i as f32);
            }
            for i in 0..4 {
                text += &format!("cube {x} {y} {} 0 22 60 3\n", 340.0 + 100.0 * i as f32);
            }
            let block = GameBlock { environment: "Stadium".into(), name: "StadiumPlatformRoad".into(), variant: 0, ground: false };
            let gate = |form| OwnGate { kind: suggested(form), seat: Seat::Middle, at: 0.0, channel: 1, opens: Opens::parse(&mut "16 60 20 all hold beat 1.5 1.5".split(' ')).ok() };
            let cut = |form| Arc::new(ModelFile::of_cut(&Cut { block: block.clone(), openings: vec![Opening { form, width: 14.0, height: 7.0, length: 80.0, gate: Some(gate(form)), ..Default::default() }], ways: Vec::new() }));
            let mut models: Vec<Arc<ModelFile>> = Form::ALL.into_iter().map(cut).collect();
            models.extend(["stone", "bricks", "oak_planks", "dirt", "glass"].map(|name| Arc::new(ModelFile::of_cube(&Cube { name: name.into(), half: false }))));
            let at = |model: usize, x: f32, y: f32, z: f32| Piece { model, pose: Pose { position: Vec3::new(x, y, z), rotation: Quat::IDENTITY, scale: 1.0 }, ground: Ground::Named };
            let mut list: Vec<Piece> = (0..24).map(|i| at(i % 3, x + if i % 2 == 0 { 90.0 } else { -90.0 }, 9.0 + 8.0 * (i / 12) as f32, 320.0 + 34.0 * (i % 12 / 2) as f32)).collect();
            list.extend((0..60).map(|i| at(3 + i % 5, x + if i % 2 == 0 { 40.0 } else { -40.0 }, 9.0, 300.0 + 8.0 * (i / 2) as f32)));
            let pieces = Pieces { models, list };
            gates(&pieces).iter().for_each(|g| text += &format!("{g}\n"));
            assert!(text.contains(" iris in round "));
            map.challenge.set_mode_text(Some(&text)).unwrap();
            map.challenge.set_pieces(pack::write(&pieces).unwrap()).unwrap();
        }
        std::fs::write(folder.join(if full { "mit.Challenge.Gbx" } else { "ohne.Challenge.Gbx" }), map.to_bytes().unwrap()).unwrap();
    }
}

/// Makes the track that comes with the add-on: a straight road with one of everything.
#[test]
#[ignore = "needs the installed game; writes assets/OpenTMF-Moving-Parts.Challenge.Gbx"]
fn a_track_with_one_of_everything() {
    use tmf_editor::challenge::{Block as Stone, Dir, flags};
    let packs = tmf_paths::find_packs(None).unwrap();
    let cat = tmf_editor::catalog::BlockCatalog::load(&tmf_pak::PackSet::open(&packs).unwrap(), Some("Stadium")).unwrap();
    let mut map = tmf_editor::map::Map::new("Stadium", "Day", "OpenTMF Moving Parts", "opentmf");
    const FROM: [u8; 2] = [16, 8];
    for i in 0..16 {
        let name = match i {
            0 => "StadiumRoadMainStartLine",
            8 => "StadiumRoadMainCheckpoint",
            15 => "StadiumRoadMainFinishLine",
            _ => "StadiumRoadMain",
        };
        map.place(&cat, Stone::new(name, [FROM[0], 1, FROM[1] + i], Dir::North, flags::GROUND)).unwrap();
    }
    let p = &mut map.challenge.parameters;
    (p.bronze, p.silver, p.gold, p.author_time) = (60_000, 50_000, 40_000, 30_000);
    // Each piece of road joins its neighbours.
    map.shape_roads(&cat);
    map.prepare_save(&cat);
    let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("../tmf-client/assets/OpenTMF-Moving-Parts.Challenge.Gbx");
    std::fs::write(&file, map.to_bytes().unwrap()).unwrap();
    let sim = ForeverSimulation::open(&packs, &file, Mode::Live).unwrap();
    let start = Vec3::from_array(sim.snapshot().unwrap().car.position);
    let faces = Faces::of(&sim.render_scene().unwrap());
    let x = 32.0 * (f32::from(FROM[0]) + 0.5);
    let y = faces.face([x, start.y + 5.0, start.z + 60.0], [x, start.y - 5.0, start.z + 60.0]).map(|(s, _)| start.y + 5.0 - 10.0 * s).expect("a road");
    let z = |cell: f32| 32.0 * (f32::from(FROM[1]) + cell);
    let mut text = String::from("opentmf-mode 2\n");
    for (what, cell, rest) in [
        // A plate opens the first gate for good.
        ("plate", 2.0, "8 6 1 latch"),
        ("gate", 4.0, "20 7 1 slide"),
        // Too slow, and the second one stays shut.
        ("switch", 5.5, "20 12 2 all 4 speed 80 1000"),
        ("gate", 6.8, "20 7 2 roll"),
        ("gate", 9.5, "20 8 3 iris"),
        ("switch", 8.5, "20 8 3 any hold beat 3 2 not cars 1 16"),
        ("lift", 11.5, "14 14 0 9 0 6 beat 5 5"),
        ("jump", 13.2, "10 6 0 13 6"),
    ] {
        text += &format!("{what} {x} {y} {} 0 {rest}\n", z(cell));
    }
    println!("{text}");
    map.challenge.set_mode_text(Some(&text)).unwrap();
    std::fs::write(&file, map.to_bytes().unwrap()).unwrap();
    assert_eq!(Course::parse(&text).unwrap().modes().collect::<Vec<_>>(), ["machines"]);
}

/// The track that comes with the add-on, driven with nothing but gas.
#[test]
fn the_track_of_the_addon_can_be_driven_to_its_finish() {
    let Some((packs, _)) = data() else { return };
    let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("../tmf-client/assets/OpenTMF-Moving-Parts.Challenge.Gbx");
    let text = tmf_editor::mode_chunk::read(&std::fs::read(&file).unwrap()).unwrap().unwrap();
    let mut y = Yard::with(1, &Course::parse(&text).unwrap(), |_| ForeverSimulation::open(&packs, &file, Mode::Live).unwrap());
    y.gas(0, true);
    let start = at(&y.sims[0].snapshot().unwrap());
    let mut last = start;
    for t in 0..6000 {
        let s = y.tick().remove(0);
        if t % 100 == 0 {
            println!("{:5.1} s: {:.1?} m from the start", t as f32 / 100.0, at(&s) - start);
        }
        if let Some(ms) = s.finish_time_ms {
            println!("finish after {ms} ms");
            return;
        }
        last = at(&s);
    }
    panic!("still at {} after a minute", last - start);
}

/// A track without machines gets nothing: no mesh, no object, no simulation around the car's.
#[test]
fn a_track_without_machines_costs_nothing() {
    let course = Course::parse("opentmf-mode 1\nitembox 0 0 9\nplate 0 0 20 0 8 8 1 hold\ngate 0 0 40 0 12 6 1").unwrap();
    let mut m = machines::Machines::new(&course, false, false);
    assert!(m.is_empty());
    let trail = m.trail(1);
    assert!(machines::Works::new(&course, false, false, &trail, 0).is_none());
    let mut out = [Vec::new()];
    m.draw(&View::default(), 0, 1.0, &[&CarState::default()], &mut out, |_| panic!("a sound"));
    assert!(out[0].is_empty());
    // Bars of co-op are drawn and stop as before.
    assert!(machines::Works::new(&course, false, true, &trail, 0).is_none());
}
