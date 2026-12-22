//! `repair_challenge <in.Replay.Gbx> <out.Replay.Gbx>`: writes the replay in the shape ForeverValidator reads
//! (see `legacy::fv_compatible`).

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let bytes = std::fs::read(&a[0]).unwrap();
    match tmf_replay::legacy::fv_compatible(&bytes).unwrap() {
        Some(out) => {
            std::fs::write(&a[1], out).unwrap();
            println!("rewritten -> {}", a[1]);
        }
        None => println!("nothing to rewrite"),
    }
}
