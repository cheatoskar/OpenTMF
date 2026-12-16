//! Compares recorded ghost samples with the simulation to pin down the sample encoding.
//! `sample_probe <packs> <replay>`; also prints raw bytes of the less known ghost chunks.

use std::path::PathBuf;

use tmf_physics::ForeverSimulation;
use tmf_replay::file::ReplayFile;
use tmf_replay::gbx::Container;
use tmf_scene::{Mode, Simulation};

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect::<Vec<_>>().join(" ")
}

fn main() {
    let args: Vec<PathBuf> = std::env::args().skip(1).map(PathBuf::from).collect();
    let (packs, replay) = (&args[0], &args[1]);
    let bytes = std::fs::read(replay).unwrap();
    let c = Container::parse(&bytes).unwrap();
    println!("header 03093000: {}", hex(&c.header_chunks[0].data));
    let body = &c.body;
    let find = |id: u32| body.windows(4).position(|w| w == id.to_le_bytes()).unwrap();
    let a = find(0x0309_200c);
    let b = find(0x0309_2019);
    println!("ghost chunks 0C..19:\n{}", hex(&body[a..b + 40]));
    let end = body.len();
    println!("body tail: {}", hex(&body[end - 120..]));

    let file = ReplayFile::parse(&bytes).unwrap();
    let s = file.ghost.samples.as_ref().unwrap();
    let mut sim = ForeverSimulation::open(packs, replay, Mode::Replay).unwrap();
    let mut snap = sim.snapshot().unwrap();
    for i in 0..s.count() {
        let t = i as u64 * u64::from(s.period_ms);
        while snap.race_time_ms < t && !snap.race_completed {
            snap = sim.step(1).unwrap();
        }
        if snap.race_time_ms != t {
            break;
        }
        if i % 25 != 0 && i > 5 {
            continue;
        }
        let x = s.sample(i);
        let car = &snap.car;
        let speed = car.linear_velocity.iter().map(|v| v * v).sum::<f32>().sqrt();
        let p = [0, 4, 8].map(|o| f32::from_le_bytes(x[o..o + 4].try_into().unwrap()));
        let u16_at = |o: usize| u16::from_le_bytes([x[o], x[o + 1]]);
        let i16_at = |o: usize| i16::from_le_bytes([x[o], x[o + 1]]);
        println!(
            "#{i:3} t={t:5} sim pos {:?} rot {:?} vel {:?} |v| {speed:.3} rpm {:.0} gear {} steer {:.3} gas {} brake {}",
            car.position,
            car.rotation,
            car.linear_velocity,
            car.rpm,
            car.gear,
            sim.raw_state().steering,
            sim.raw_state().accelerate,
            sim.raw_state().brake
        );
        println!(
            "      file pos {p:?} angle {} head {} pitch {} speed {} vh {} vp {}  rest {}",
            u16_at(12),
            i16_at(14),
            i16_at(16),
            i16_at(18),
            x[20] as i8,
            x[21] as i8,
            hex(&x[22..])
        );
    }
}
