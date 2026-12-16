//! Writes the sounds of the client start (logo and zoom jingles, menu music) as 16 bit WAV files for an offline
//! spectrum check: `startup_wav <Packs> <out dir>`. Plays nothing.

use std::io::Write;
use tmf_audio::{MusicTrack, UiSound};

fn write_wav(path: &std::path::Path, rate: u32, frames: &[[f32; 2]]) {
    let mut b = Vec::new();
    let data = (frames.len() * 4) as u32;
    b.extend_from_slice(b"RIFF");
    b.extend_from_slice(&(36 + data).to_le_bytes());
    b.extend_from_slice(b"WAVEfmt ");
    b.extend_from_slice(&16u32.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&2u16.to_le_bytes());
    b.extend_from_slice(&rate.to_le_bytes());
    b.extend_from_slice(&(rate * 4).to_le_bytes());
    b.extend_from_slice(&4u16.to_le_bytes());
    b.extend_from_slice(&16u16.to_le_bytes());
    b.extend_from_slice(b"data");
    b.extend_from_slice(&data.to_le_bytes());
    for f in frames {
        for s in f {
            b.extend_from_slice(&((s.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes());
        }
    }
    std::fs::File::create(path).and_then(|mut f| f.write_all(&b)).expect("write wav");
}

fn main() {
    let mut a = std::env::args().skip(1);
    let packs = a.next().expect("Packs folder");
    let out = std::path::PathBuf::from(a.next().expect("output folder"));
    std::fs::create_dir_all(&out).expect("output folder");
    let set = tmf_pak::PackSet::open(std::path::Path::new(&packs)).expect("packs");
    let samples = tmf_audio::ui::load(&set);
    for (name, s) in [("intro1", UiSound::Intro1), ("intro2", UiSound::Intro2)] {
        let p = samples[s as usize].as_ref().expect("sample");
        println!("{name}: {} Hz, {:.2} s", p.rate, p.duration_s());
        write_wav(&out.join(format!("{name}.wav")), p.rate, &p.frames);
    }
    if let Some(src) = tmf_audio::music::menu_music(&set) {
        let t = MusicTrack::load(&set, &src).expect("menu music");
        let n = (t.rate as usize * 8).min(t.frames.len());
        let frames: Vec<[f32; 2]> = t.frames[..n].iter().map(|f| [f32::from(f[0]) / 32768.0, f32::from(f[1]) / 32768.0]).collect();
        println!("menu music {}: {} Hz, first {:.1} s", src.name(), t.rate, n as f64 / f64::from(t.rate));
        write_wav(&out.join("menu-music.wav"), t.rate, &frames);
    }
}
