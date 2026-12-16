//! CPU cost of the vehicle effects on a recorded drive.
//!
//! Usage: `fx-bench <input.txt> [--packs <dir>] [--env <name>] [--repeat <n>] [--gap-ms <ms>]`; the gap
//! keeps this thread busy between frames like a render loop does (idle workers fall asleep). The input holds one line
//! `cam px py pz fx fy fz`, then one line per tick:
//! `time_ms pos(3) rot(4) vel(3) {contact_pos(3) contact surface sliding}×4 car_sliding`.
//! Prints update and frame times plus a checksum of the frame (identical output ⇔ identical checksum).

use std::path::PathBuf;
use std::time::Instant;

use tmf_fx::{EmitterTable, FxCamera, FxModels, Quality, VehicleFx, VehicleInput, VehicleStruct, WheelInput};
use tmf_pak::PackSet;

fn parse(path: &str) -> (FxCamera, Vec<VehicleInput>) {
    let text = std::fs::read_to_string(path).expect("read input");
    let mut lines = text.lines();
    let cam: Vec<f32> = lines.next().expect("cam line").split_whitespace().skip(1).map(|s| s.parse().unwrap()).collect();
    let camera = FxCamera::looking([cam[0], cam[1], cam[2]], [cam[3], cam[4], cam[5]]);
    let inputs = lines
        .filter(|l| !l.trim().is_empty())
        .map(|l| {
            let v: Vec<f64> = l.split_whitespace().map(|s| s.parse().unwrap()).collect();
            let f = |i: usize| v[i] as f32;
            let v3 = |i: usize| [f(i), f(i + 1), f(i + 2)];
            VehicleInput {
                time_ms: v[0] as i64,
                position: v3(1),
                rotation: [f(4), f(5), f(6), f(7)],
                velocity: v3(8),
                wheels: std::array::from_fn(|k| {
                    let b = 11 + 6 * k;
                    WheelInput { contact_pos: v3(b), contact: v[b + 3] != 0.0, surface: v[b + 4] as u16, sliding: v[b + 5] != 0.0 }
                }),
                sliding: v[35] != 0.0,
                lights_on: false,
            }
        })
        .collect();
    (camera, inputs)
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let arg = |name: &str| args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned();
    let (camera, inputs) = parse(args.get(1).expect("fx-bench <input.txt>"));
    let packs_dir = tmf_paths::find_packs(arg("--packs").map(PathBuf::from).as_deref()).expect("packs folder (--packs)");
    let packs = PackSet::open(&packs_dir).expect("open paks");
    let env = arg("--env").unwrap_or_else(|| "Stadium".into());
    let repeat: usize = arg("--repeat").and_then(|s| s.parse().ok()).unwrap_or(50);
    let gap = arg("--gap-ms").and_then(|s| s.parse::<f64>().ok()).map(|ms| std::time::Duration::from_secs_f64(ms / 1000.0));

    let (table, _) = EmitterTable::load_or_stand_in(&packs, VehicleStruct::for_environment(&env));
    let models = FxModels::load(&packs, &table, Quality::High);
    let mut fx = VehicleFx::new(&models, &table, Quality::High, 0x7f4a_7c15);

    let t = Instant::now();
    for input in &inputs {
        fx.update(input);
    }
    let update_ms = t.elapsed().as_secs_f64() * 1e3 / inputs.len().max(1) as f64;
    let time = inputs.last().map_or(0, |i| i.time_ms) as f64;

    let mut times = Vec::with_capacity(repeat);
    let mut frame = fx.frame(time, &camera);
    for _ in 0..repeat {
        let t = Instant::now();
        fx.recycle(std::mem::take(&mut frame));
        frame = std::hint::black_box(fx.frame(time, &camera));
        times.push(t.elapsed().as_secs_f64() * 1e3);
        if let Some(gap) = gap {
            // Busy, like a render loop: this thread stays hot while idle workers fall asleep.
            let t = Instant::now();
            while t.elapsed() < gap {
                std::hint::spin_loop();
            }
        }
    }
    times.sort_by(f64::total_cmp);

    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    let mut eat = |bytes: &[u8]| {
        for &b in bytes {
            hash = (hash ^ u64::from(b)).wrapping_mul(0x100_0000_01b3);
        }
    };
    for r in &frame.ribbons {
        eat(bytemuck::cast_slice(&r.vertices));
    }
    for b in &frame.billboards {
        eat(bytemuck::cast_slice(&b.billboards));
    }
    println!(
        "{} Ticks, update {:.4} ms/Tick; frame min {:.4} / Median {:.4} ms; {} alive, {} billboards, {} ribbon segments, checksum {hash:016x}",
        inputs.len(),
        update_ms,
        times[0],
        times[times.len() / 2],
        fx.system().live_count(),
        frame.billboard_count(),
        frame.ribbon_segment_count(),
    );
}
