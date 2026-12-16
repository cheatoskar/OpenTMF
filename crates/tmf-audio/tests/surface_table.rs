//! Real-data check of the surface id to sound mapping for every car (needs the TMUF packs; `-- --ignored`).
//! `TMF_SURFACE_DUMP=<dir>` additionally writes every texture and skid sample as 32-bit float WAV for analysis.

use tmf_audio::SoundBank;
use tmf_audio::model::{skid_slot, surface_slot};
use tmf_pak::PackSet;

const ENVS: [&str; 7] = ["Stadium", "Speed", "Alpine", "Rally", "Bay", "Coast", "Island"];
const NAMES: [(u8, &str); 12] = [
    (0, "Concrete"),
    (1, "Pavement"),
    (2, "Grass"),
    (3, "Ice"),
    (4, "Metal"),
    (5, "Sand"),
    (6, "Dirt"),
    (8, "DirtRoad"),
    (13, "Water"),
    (14, "Wood"),
    (16, "Asphalt"),
    (21, "Snow"),
];

fn file(l: &Option<tmf_audio::bank::Layer>) -> String {
    l.as_ref()
        .and_then(|l| l.comp.sample.as_deref())
        .map_or("-".into(), |s| s.trim_start_matches("WavData\\").trim_end_matches(".wav").to_string())
}

fn write_wav(path: &std::path::Path, pcm: &tmf_audio::pcm::Pcm) {
    let mut d = Vec::new();
    for f in &pcm.frames {
        d.extend_from_slice(&f[0].to_le_bytes());
        d.extend_from_slice(&f[1].to_le_bytes());
    }
    let mut v = b"RIFF".to_vec();
    v.extend_from_slice(&(36 + d.len() as u32).to_le_bytes());
    v.extend_from_slice(b"WAVEfmt ");
    v.extend_from_slice(&16u32.to_le_bytes());
    v.extend_from_slice(&3u16.to_le_bytes());
    v.extend_from_slice(&2u16.to_le_bytes());
    v.extend_from_slice(&pcm.rate.to_le_bytes());
    v.extend_from_slice(&(pcm.rate * 8).to_le_bytes());
    v.extend_from_slice(&8u16.to_le_bytes());
    v.extend_from_slice(&32u16.to_le_bytes());
    v.extend_from_slice(b"data");
    v.extend_from_slice(&(d.len() as u32).to_le_bytes());
    v.extend_from_slice(&d);
    std::fs::write(path, v).unwrap();
}

#[test]
#[ignore]
fn car_by_surface_table() {
    let set = PackSet::open(tmf_paths::find_packs(None).expect("Packs folder")).expect("packs");
    let dump = std::env::var("TMF_SURFACE_DUMP").ok();
    for env in ENVS {
        let bank = SoundBank::load(&set, env).unwrap();
        let tex = |s: usize| bank.surfaces[s].texture.is_some();
        let skid = |s: usize| bank.surfaces[s].skid.is_some() || bank.skid_front.get(s).is_some_and(Option::is_some);
        let own: Vec<usize> = (0..bank.surfaces.len()).filter(|&s| tex(s)).collect();
        println!("== {env}: own texture slots {own:?}");
        for (id, name) in NAMES {
            let t = surface_slot(id, tex);
            let k = skid_slot(id, skid);
            println!(
                "{env:8} {id:2} {name:9} texture slot {t:2} {:14} skid slot {k:2} {}",
                file(&bank.surfaces[t].texture),
                file(&bank.surfaces[k].skid.clone().or(bank.skid_front[k].clone()))
            );
        }
        for id in [6u8, 8, 17] {
            let k = skid_slot(id, skid);
            let name = file(&bank.surfaces[k].skid.clone().or(bank.skid_front[k].clone()));
            assert!(name.ends_with("SkidMud"), "{env} dirt id {id}: skid {name}");
            let t = file(&bank.surfaces[surface_slot(id, tex)].texture);
            if env == "Rally" || env == "Speed" || env == "Alpine" {
                assert!(t.ends_with("TextureDirtRoad"), "{env} id {id}: {t}");
            } else {
                assert!(t.ends_with("TextureSand"), "{env} id {id}: {t}");
            }
        }
        let front: Vec<usize> = (0..bank.skid_front.len()).filter(|&s| bank.skid_front[s].is_some()).collect();
        println!("   rear skid slots {:?}, front skid slots {front:?}", (0..bank.surfaces.len()).filter(|&s| bank.surfaces[s].skid.is_some()).collect::<Vec<_>>());
        if let Some(dir) = &dump {
            let dir = std::path::Path::new(dir);
            std::fs::create_dir_all(dir).unwrap();
            for (s, l) in bank.skid_front.iter().enumerate() {
                if let Some(l) = l {
                    write_wav(&dir.join(format!("{env}_front{s}_{}.wav", file(&Some(l.clone())).replace('\\', "_"))), &l.pcm);
                }
            }
            for (s, l) in bank.surfaces.iter().enumerate() {
                for (kind, layer) in [("tex", &l.texture), ("skid", &l.skid)] {
                    if let Some(l) = layer {
                        write_wav(&dir.join(format!("{env}_{kind}{s}_{}.wav", file(&Some(l.clone())).replace('\\', "_"))), &l.pcm);
                    }
                }
            }
        }
    }
}
