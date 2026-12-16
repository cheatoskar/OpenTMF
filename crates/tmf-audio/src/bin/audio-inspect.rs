//! Dev tool: dumps sound descriptions from the packs or GameData.
//!
//! `audio-inspect --refs <path>...`    class and sample references (header only, exact)
//! `audio-inspect --engine <path>...`  parsed engine components
//! `audio-inspect --surface <path>...` populated surface slots
//! `audio-inspect --bank <env>...`     everything `SoundBank::load` produced
//! `audio-inspect --raw <path>...`     decoded body bytes of any pak file (RAW_OUT=<file> writes them)
//! `audio-inspect --sounds <pack>...`  every `CPlugSound` of a pack: sample, volume, mode (chunk 0901A00D)

use std::sync::Arc;

use tmf_audio::SoundBank;
use tmf_audio::desc::{self, ENGINE_RULE, SURFACE_RULE};
use tmf_audio::pcm::Pcm;
use tmf_pak::PackSet;

fn slots(b: &SoundBank, pick: impl Fn(&tmf_audio::bank::SurfaceLoops) -> bool) -> Vec<usize> {
    b.surfaces
        .iter()
        .enumerate()
        .filter(|(_, s)| pick(s))
        .map(|(i, _)| i)
        .collect()
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some((mode, rest)) = args.split_first() else {
        eprintln!("usage: audio-inspect --refs|--engine|--surface|--bank <args>");
        return;
    };
    let packs = tmf_paths::find_packs(None).expect("game install not found (set TMF_PACKS)");
    let set = PackSet::open(packs).expect("packs");
    for a in rest {
        match mode.as_str() {
            "--refs" => match desc::header_refs(&set, a) {
                Ok((class, refs)) => println!("{a}: class {class:08x} {refs:?}"),
                Err(e) => println!("{a}: {e}"),
            },
            "--engine" => match desc::read_engine(&set, a, ENGINE_RULE) {
                Ok(d) => println!("{a}\n{d:#?}"),
                Err(e) => println!("{a}: {e}"),
            },
            "--surface" => match desc::read_surface(&set, a, SURFACE_RULE) {
                Ok(d) => {
                    for (i, s) in d.slots.iter().enumerate().filter(|(_, s)| {
                        s.impact_small.is_some()
                            || s.impact_big.is_some()
                            || s.texture.is_some()
                            || s.skid.is_some()
                    }) {
                        println!("slot {i}: {s:?}");
                    }
                }
                Err(e) => println!("{a}: {e}"),
            },
            "--bank" => match SoundBank::load(&set, a) {
                Ok(b) => {
                    println!("environment {} max_rpm {}", b.environment, b.max_rpm);
                    for l in &b.engine {
                        println!("  engine {:?} {:?} vol {}", l.comp.sample, l.comp.fade, l.comp.volume);
                    }
                    let has = |o: &Option<Arc<Pcm>>| o.is_some();
                    println!(
                        "  checkpoint {} finish {} respawn {} turbo {} roar {} wind {} brakes {} vibration {}",
                        has(&b.checkpoint),
                        has(&b.finish),
                        has(&b.respawn),
                        has(&b.turbo),
                        has(&b.roar),
                        has(&b.wind),
                        has(&b.brakes),
                        has(&b.vibration)
                    );
                    println!("  countdown {:?}", b.countdown.iter().map(has).collect::<Vec<_>>());
                    println!("  gear changes {}", b.gear_change.len());
                    println!(
                        "  texture slots {:?}, skid slots {:?}",
                        slots(&b, |s| s.texture.is_some()),
                        slots(&b, |s| s.skid.is_some())
                    );
                    for n in &b.notes {
                        println!("  note: {n}");
                    }
                }
                Err(e) => println!("{a}: {e}"),
            },
            "--sounds" => {
                for f in set.list().iter().filter(|f| f.class_id == desc::CLASS_SOUND && f.pack.eq_ignore_ascii_case(a)) {
                    let path = format!("{}:{}", f.pack, f.path);
                    let sample = desc::header_refs(&set, &path).ok().and_then(|(_, r)| r.into_iter().next()).unwrap_or_default();
                    let raw = set.read(&path).unwrap_or_default();
                    let v = desc::volume_of(&raw).map_or("-".into(), |v| format!("{v:.3}"));
                    let mode = desc::mode_of(&raw).map_or("-".into(), |m| m.to_string());
                    println!("{path}	{sample}	volume {v}	mode {mode}");
                }
            }
            "--raw" => match set.open_stream(a) {
                Ok(mut st) => {
                    let mut buf = vec![0u8; st.len()];
                    match st.read(&mut buf) {
                        Ok(()) => {
                            let out = std::env::var("RAW_OUT").unwrap_or_default();
                            if out.is_empty() {
                                println!("{a}: {} bytes (set RAW_OUT=<file> to save)", buf.len());
                            } else {
                                std::fs::write(&out, &buf).expect("write");
                                println!("{a}: {} bytes -> {out}", buf.len());
                            }
                        }
                        Err(e) => println!("{a}: {e}"),
                    }
                }
                Err(e) => println!("{a}: {e}"),
            },
            "--scan-music" => {
                let mut stack = vec![std::path::PathBuf::from(a)];
                while let Some(d) = stack.pop() {
                    let Ok(rd) = std::fs::read_dir(&d) else { continue };
                    for e in rd.flatten() {
                        let p = e.path();
                        if p.is_dir() {
                            stack.push(p);
                        } else if p.to_string_lossy().to_ascii_lowercase().ends_with(".challenge.gbx") {
                            let Ok(bytes) = std::fs::read(&p) else { continue };
                            let Ok(g) = tmf_gbx::Gbx::parse(&bytes) else { continue };
                            let id = 0x0304_3024u32.to_le_bytes();
                            if let Some(at) = g.body.windows(4).position(|w| w == id) {
                                let end = (at + 96).min(g.body.len());
                                println!("{}: at {at} {:02x?}", p.display(), &g.body[at..end]);
                            }
                        }
                    }
                }
            }
            "--base" => {
                let raw = set.read(a).unwrap_or_default();
                println!("{a}: volume {:?} mode {:?}", desc::volume_of(&raw), desc::mode_of(&raw));
            }
            other => println!("unknown mode {other}"),
        }
    }
}
