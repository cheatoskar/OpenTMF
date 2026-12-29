//! When the tyres mark and squeal, against the game's own ghosts and at measured speeds.

use std::path::{Path, PathBuf};

use tmf_audio::SoundBank;
use tmf_audio::model::{skid_level, skid_shares};
use tmf_fx::{EmitterDef, EmitterTable, VehicleInput, VehicleStruct, WheelInput};
use tmf_pak::PackSet;
use tmf_physics::ForeverSimulation;
use tmf_physics::sandbox::{self as sys, FvInputEvent};
use tmf_replay::GhostTrack;
use tmf_scene::{Mode, Simulation};

const ENVIRONMENTS: [(&str, &str); 7] =
    [("Stadium", "Stadium"), ("Island", "Island"), ("Bay", "Bay"), ("Coast", "Coast"), ("Rally", "Rally"), ("Snow", "Alpine"), ("Desert", "Speed")];

fn packs() -> PathBuf {
    tmf_paths::find_packs(None).expect("Packs folder (TMF_PACKS)")
}

fn star_tracks(env: &str) -> Vec<PathBuf> {
    fn add(dir: &Path, out: &mut Vec<PathBuf>) {
        for p in std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()) {
            if p.is_dir() {
                add(&p, out);
            } else if p.to_string_lossy().to_ascii_lowercase().ends_with(".replay.gbx") {
                out.push(p);
            }
        }
    }
    let mut out = Vec::new();
    add(&packs().parent().unwrap().join("GameData/Tracks/Campaigns/StarTrack").join(env), &mut out);
    out.sort();
    out
}

/// What the player sees and hears of the tyres: emitters by model name, and the volume of the two skid loops.
struct Shown {
    table: EmitterTable,
    bank: SoundBank,
}

impl Shown {
    fn new(set: &PackSet, env: &str, pack: &str) -> Shown {
        Shown { table: EmitterTable::load(set, VehicleStruct::for_environment(env)).unwrap(), bank: SoundBank::load(set, pack).unwrap() }
    }

    fn wheels(&self, model: &str, input: &VehicleInput) -> Vec<usize> {
        let of = |e: &&EmitterDef| e.models[1].as_deref().is_some_and(|m| m.contains(model));
        self.table.emitters.iter().filter(of).filter(|e| e.wheel_runs(input)).filter_map(|e| e.wheel).collect()
    }

    /// Front and rear loop, 1 = the volume of the description.
    fn skid(&self, input: &VehicleInput) -> [f32; 2] {
        let shares = skid_shares(input.wheels.map(|w| w.sliding || input.burnout), input.wheels.map(|w| w.contact));
        let loops = [self.bank.skid_front.get(16).and_then(Option::as_ref), self.bank.surfaces[16].skid.as_ref()];
        std::array::from_fn(|i| loops[i].map_or(0.0, |l| skid_level(&l.comp, shares[i]).0 / l.comp.volume))
    }
}

fn input(ground: [(u16, bool); 4], contact: [bool; 4], burnout: bool) -> VehicleInput {
    let wheels = std::array::from_fn(|i| WheelInput { contact: contact[i], surface: ground[i].0, sliding: ground[i].1, ..Default::default() });
    VehicleInput { wheels, burnout, ..Default::default() }
}

/// The author replays of every environment: the flags the game wrote into its ghosts, and what we show from the physics.
#[test]
#[ignore = "needs the installed game"]
fn marks_and_skids_follow_the_ghosts_of_the_game() {
    let set = PackSet::open(packs()).unwrap();
    let mut failed = Vec::new();
    for (env, pack) in ENVIRONMENTS {
        let shown = Shown::new(&set, env, pack);
        for (name, l) in [("front", shown.bank.skid_front[16].as_ref()), ("rear", shown.bank.surfaces[16].skid.as_ref())] {
            println!("{env:8} {name} skid loop {:?}", l.map(|l| &l.comp));
        }
        let (mut samples, mut wheels, mut wrong, mut marks, mut ghost_marks) = (0usize, 0usize, 0usize, 0usize, 0usize);
        let mut skid = [0.0f32; 2];
        for replay in star_tracks(env) {
            let ghost = GhostTrack::from_recorded_samples(&replay).unwrap_or_else(|e| panic!("{replay:?}: {e}"));
            let mut sim = ForeverSimulation::open(&packs(), &replay, Mode::Replay).unwrap();
            let end = ghost.finish_ms.unwrap_or(ghost.duration_ms());
            for (i, t) in ghost.ticks.iter().enumerate().skip(1) {
                let time = i as u32 * ghost.period_ms - ghost.lag_ms;
                if time > end {
                    break;
                }
                let mut s = sim.snapshot().unwrap();
                while s.race_time_ms < u64::from(time) && !s.race_completed {
                    s = sim.step(1).unwrap();
                }
                if s.race_time_ms != u64::from(time) {
                    break;
                }
                let v = &t.vehicle;
                let theirs = input(std::array::from_fn(|w| (u16::from(v.surface(w)), v.sliding(w))), std::array::from_fn(|w| v.contact(w)), v.burnout());
                let ours = input(sim.wheel_ground().unwrap(), s.car.wheel_contact, s.car.burnout);
                samples += 1;
                for w in 0..4 {
                    let state = |i: &VehicleInput| (i.wheels[w].contact, i.wheels[w].contact && i.wheels[w].sliding);
                    wheels += usize::from(state(&theirs).0);
                    wrong += usize::from(state(&theirs) != state(&ours));
                }
                marks += shown.wheels("AsphaltMarks", &ours).len();
                ghost_marks += shown.wheels("AsphaltMarks", &theirs).len();
                for (sum, x) in skid.iter_mut().zip(shown.skid(&ours)) {
                    *sum += x;
                }
            }
        }
        let share = |n: usize| 100.0 * n as f32 / (4 * samples).max(1) as f32;
        println!(
            "{env:8} {samples} samples, {wheels} wheels on the ground, {wrong} with another flag; marks {:.1} % (ghosts {:.1} %), skid loops {:.1} and {:.1} %",
            share(marks), share(ghost_marks), 100.0 * skid[0] / samples.max(1) as f32, 100.0 * skid[1] / samples.max(1) as f32
        );
        if samples < 1000 || wrong * 1000 > wheels || share(marks.abs_diff(ghost_marks)) > 0.1 {
            failed.push(env);
        }
    }
    assert!(failed.is_empty(), "{failed:?}");
}

/// Full lock at one speed after the other on the level road of StarIslandA2.
#[test]
#[ignore = "needs the installed game"]
fn an_island_car_at_full_lock() {
    const FROM_MS: u32 = 2700;
    let set = PackSet::open(packs()).unwrap();
    let shown = Shown::new(&set, "Island", "Island");
    let replay = star_tracks("Island").into_iter().find(|p| p.to_string_lossy().contains("StarIslandA2")).expect("StarIslandA2");
    let mut sim = ForeverSimulation::open(&packs(), &replay, Mode::Replay).unwrap();
    let mut before: Vec<FvInputEvent> = sim.inputs().unwrap();
    before.retain(|e| e.time_ms < FROM_MS as i32);
    let mut rows = Vec::new();
    for lock in [1.0f32, 0.5, 0.25] {
        for kmh in [100, 150, 200, 250, 300, 350, 400, 450, 500, 600, 700] {
            sim.restart().unwrap();
            let mut events = before.clone();
            let event = FvInputEvent { time_ms: FROM_MS as i32, action: sys::FV_ACTION_ACCELERATE, kind: sys::FV_VALUE_SWITCH, switch_state: sys::FV_SWITCH_PRESSED, ..Default::default() };
            events.push(event);
            events.push(FvInputEvent { action: sys::FV_ACTION_STEER, kind: sys::FV_VALUE_ANALOG, switch_state: 0, analog: (lock * sys::FV_ANALOG_SCALE as f32) as i32, ..event });
            sim.replace_all_inputs(&events).unwrap();
            let mut s = sim.snapshot().unwrap();
            while s.race_time_ms < u64::from(FROM_MS) {
                s = sim.step(1).unwrap();
            }
            let height = s.car.position[1];
            let mut m = sim.motion().unwrap();
            let speed = m.velocity.iter().map(|v| v * v).sum::<f32>().sqrt();
            m.velocity = m.velocity.map(|v| v * kmh as f32 / 3.6 / speed);
            m.angular_velocity = [0.0; 3];
            sim.set_motion(&m).unwrap();
            let (mut n, mut slide, mut marks, mut smoke, mut skid) = (0usize, [0usize; 2], [0usize; 2], 0usize, [0.0f32; 2]);
            for tick in 0..70 {
                s = sim.step(1).unwrap();
                let ground = sim.wheel_ground().unwrap();
                let level = (s.car.position[1] - height).abs() < 0.5 && ground.iter().all(|g| g.0 == 16);
                if s.car.wheel_contact != [true; 4] || !level {
                    break;
                }
                if tick < 5 {
                    continue;
                }
                let now = input(ground, s.car.wheel_contact, s.car.burnout);
                n += 1;
                for axle in 0..2 {
                    slide[axle] += usize::from(ground[2 * axle].1 || ground[2 * axle + 1].1);
                    marks[axle] += usize::from(shown.wheels("AsphaltMarks", &now).iter().any(|w| w / 2 == axle));
                    skid[axle] += shown.skid(&now)[axle];
                }
                smoke += usize::from(!shown.wheels("AsphaltSmoke", &now).is_empty());
            }
            let share = |x: usize| 100 * x / n.max(1);
            println!(
                "lock {lock:.2} {kmh:4} km/h, {n:2} ticks: physics slides front {:3} rear {:3} %; marks front {:3} rear {:3} %, smoke {:3} %; skid loops front {:3.0} rear {:3.0} %",
                share(slide[0]), share(slide[1]), share(marks[0]), share(marks[1]), share(smoke), 100.0 * skid[0] / n.max(1) as f32, 100.0 * skid[1] / n.max(1) as f32
            );
            rows.push((lock, kmh, n, slide, marks, smoke, skid));
        }
    }
    for (lock, kmh, n, slide, marks, smoke, skid) in rows {
        assert!(n >= 15, "{lock} {kmh}: {n} ticks");
        assert_eq!(slide[1] > 0, lock == 1.0 && kmh >= 400, "{lock} {kmh}: the rear axle");
        assert!(marks[1] <= slide[1] && smoke <= slide[1], "{lock} {kmh}: rear marks or smoke without a sliding rear wheel");
        assert!(slide[1] > 0 || skid[1] <= 0.34 * n as f32, "{lock} {kmh}: a slide of the front wheels alone is not at full volume");
    }
}
