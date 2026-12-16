//! `state_probe <packs> <replay>`: one TSV line per recorded ghost sample with its 39 vehicle-state
//! bytes (offset 22..61) next to the simulated state at the sample's tick (race time 100*i - 10),
//! for working out the byte meanings.

use std::path::PathBuf;

use tmf_physics::ForeverSimulation;
use tmf_replay::file::ReplayFile;
use tmf_scene::{Mode, Simulation};

fn main() {
    let args: Vec<PathBuf> = std::env::args().skip(1).map(PathBuf::from).collect();
    let (packs, replay) = (&args[0], &args[1]);
    let file = ReplayFile::read_path(replay).unwrap();
    let s = file.ghost.samples.as_ref().unwrap();
    let mut sim = ForeverSimulation::open(packs, replay, Mode::Replay).unwrap();
    let mut snap = sim.snapshot().unwrap();
    let (mut dist, mut fwd) = (0f64, 0f64);
    print!("i\tt");
    for b in 22..s.sample_size {
        print!("\tb{b}");
    }
    println!(
        "\tsteer\tgas\tbrake\trpm\tgear\tspeed\tsigned\tturbo\tturning\tcontact\tsliding\tsurface\tangx\tangy\tangz\tlocx\tlocy\tlocz\tw0spin\tw0steer\tw2spin\tfree\tburn\tlat\tslid\tcomp\tdist\tfwd\ta0\ta1\ta2\ta3"
    );
    for i in 0..s.count() {
        let tick = if i == 0 { 0 } else { i as u64 * 10 - 1 };
        while snap.tick < tick && !snap.race_completed {
            snap = sim.step(1).unwrap();
            let c = &sim.raw_state().car;
            dist += f64::from(c.signed_speed) * 0.01;
            fwd += f64::from(c.local_speed[2]) * 0.01;
        }
        let done = snap.tick != tick;
        let x = s.sample(i);
        print!("{i}\t{}", if done { -1 } else { snap.race_time_ms as i64 });
        for b in &x[22..] {
            print!("\t{b}");
        }
        let st = sim.raw_state();
        let c = &st.car;
        let w = sim.wheel_states().unwrap_or_default();
        let turns = sim.wheel_turns().unwrap_or_default();
        println!(
            "\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{:?}\t{:?}\t{:?}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
            st.steering,
            st.accelerate,
            st.brake,
            c.rpm,
            c.gear,
            c.linear_speed.iter().map(|v| v * v).sum::<f32>().sqrt(),
            c.signed_speed,
            c.turbo,
            c.turning_rate,
            c.wheel_contact,
            c.wheel_sliding,
            c.wheel_surface,
            c.angular_speed[0],
            c.angular_speed[1],
            c.angular_speed[2],
            c.local_speed[0],
            c.local_speed[1],
            c.local_speed[2],
            w[0].spin,
            w[0].steer,
            w[2].spin,
            c.free_wheeling,
            c.burning,
            c.lateral_contact,
            c.sliding,
            snap.race_completed as u8,
            dist,
            fwd,
            turns[0],
            turns[1],
            turns[2],
            turns[3],
        );
    }
}
