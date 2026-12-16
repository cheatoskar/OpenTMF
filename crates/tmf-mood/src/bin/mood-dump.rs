//! Prints the mood parameters with their sources.
//! `mood-dump [--env Stadium] [--mood Day] [challenge or replay files...]`

use tmf_mood::read::{read_mood, read_mood_for_file};
use tmf_mood::{Mood, MoodParams};
use tmf_pak::PackSet;

fn print(p: &MoodParams, notes: &[String]) {
    println!("== {} {}", p.environment, p.mood);
    for (name, value, source) in p.table() {
        println!("  {name:<26} {value:<48} {source}");
    }
    let s = &p.sky_gradient.value;
    let rows: Vec<String> = s
        .iter()
        .map(|r| format!("({:.0},{:.0},{:.0},{:.2})", r[0] * 255.0, r[1] * 255.0, r[2] * 255.0, r[3]))
        .collect();
    println!("  sky rows zenith->horizon: {}", rows.join(" "));
    if let Some(f) = &p.remap_folder {
        println!("  remap folder: {f}");
    }
    for n in notes {
        println!("  ! {n}");
    }
}

fn main() {
    let mut env = "Stadium".to_string();
    let mut moods: Vec<Mood> = Mood::ALL.to_vec();
    let mut files = Vec::new();
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--env" => env = args.next().expect("--env value"),
            "--mood" => {
                moods = vec![Mood::from_decoration(&args.next().expect("--mood value")).expect("mood")]
            }
            _ => files.push(a),
        }
    }
    let set = PackSet::open(tmf_paths::find_packs(None).expect("packs folder")).expect("packs");
    if files.is_empty() {
        for m in moods {
            let (p, notes) = read_mood(&set, &env, m);
            print(&p, &notes);
        }
    }
    for f in files {
        let bytes = std::fs::read(&f).expect("read file");
        match read_mood_for_file(&set, &bytes) {
            Ok((id, p, notes)) => {
                println!("{f}: {} env {} decoration {}", id.name, id.environment, id.decoration);
                print(&p, &notes);
            }
            Err(e) => println!("{f}: {e}"),
        }
    }
}
