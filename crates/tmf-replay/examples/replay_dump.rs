//! `replay_dump <file.Replay.Gbx> [packs]`: prints header, ghost chunks, inputs and samples.
//! With `packs`, also the input list ForeverSimulation reads, for comparison.

use std::path::PathBuf;

use tmf_replay::file::ReplayFile;

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect::<Vec<_>>().join(" ")
}

fn main() {
    let path = PathBuf::from(std::env::args().nth(1).expect("path"));
    let r = ReplayFile::read_path(&path).unwrap();
    println!("Header: {:?}", r.info);
    println!("XML: {:?}", r.xml);
    println!("Track: {:?} ({} B)", r.map_info().map(|m| (m.uid().to_string(), m.name)), r.embedded_map.len());
    let g = &r.ghost;
    println!(
        "Ghost: time {:?} respawns {:?} stunts {:?} uid {} login {} nick {:?} vehicle {:?}",
        g.race_time_ms, g.respawns, g.stunt_score, g.map_uid, g.login, g.nickname, g.vehicle
    );
    println!("Checkpoints: {:?}", g.checkpoints);
    if let Some(s) = &g.samples {
        println!(
            "Samples: class {:08x} period {} version {} size {} count {}",
            s.class_id,
            s.period_ms,
            s.state_version,
            s.sample_size,
            s.count()
        );
        for i in [0usize, 1, 2, 10, 100, 300] {
            if i < s.count() {
                println!("  #{i:4}: {}", hex(s.sample(i)));
            }
        }
    }
    if let Some(i) = &g.inputs {
        println!(
            "Inputs: duration {} version {} actions {:?} capacity {} n {} seed {:#x}",
            i.duration_ms,
            i.version,
            i.actions,
            i.capacity,
            i.events.len(),
            i.validation_seed
        );
        println!("  tail a {:?} bytes {} b {:?}", i.tail_string_a, hex(&i.tail_bytes), i.tail_string_b);
        for e in i.events.iter().take(12) {
            println!("  {:7} {:12} {:#08x}", e.time_ms, i.actions[e.action as usize], e.value);
        }
        println!("  …");
        for e in i.events.iter().rev().take(4).collect::<Vec<_>>().into_iter().rev() {
            println!("  {:7} {:12} {:#08x}", e.time_ms, i.actions[e.action as usize], e.value);
        }
    }
    if let Some(packs) = std::env::args().nth(2) {
        let sim = tmf_physics::ForeverSimulation::open(packs.as_ref(), &path, tmf_scene::Mode::Replay).unwrap();
        let ev = sim.inputs().unwrap();
        println!("FV inputs: {}", ev.len());
        for e in ev.iter().take(12) {
            println!("  {e:?}");
        }
        for e in ev.iter().rev().take(4).collect::<Vec<_>>().into_iter().rev() {
            println!("  {e:?}");
        }
    }
}
