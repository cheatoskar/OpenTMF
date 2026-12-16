//! `events_dump <packs> <replay> [from_ms to_ms]`: FV input events of a replay in a time window.
use tmf_scene::Mode;

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let sim = tmf_physics::ForeverSimulation::open(a[0].as_ref(), a[1].as_ref(), Mode::Replay).unwrap();
    let (from, to) = (a.get(2).map_or(i32::MIN, |s| s.parse().unwrap()), a.get(3).map_or(i32::MAX, |s| s.parse().unwrap()));
    let ev = sim.inputs().unwrap();
    println!("{} events", ev.len());
    for e in ev.iter().filter(|e| e.time_ms >= from && e.time_ms <= to) {
        println!("{:7} action {} kind {} switch {} analog {}", e.time_ms, e.action, e.kind, e.switch_state, e.analog);
    }
}
