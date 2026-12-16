//! Engine sound overrides from vehicle skin ZIPs (`EngineIdle`, `EngineLow`, `EngineMid`,
//! `EngineFast`, `EngineRev`, `EngineRev2` in `.wav` or `.ogg`).
//!
//! Original behaviour:
//! - Each vehicle's `CGameSkin` remaps named `Engine*` entries (without extension, class
//!   `CPlugFileSnd` = `.wav` or `.ogg`) matched case-insensitively by stem inside the skin ZIP.
//! - Only entries present in the ZIP are overridden; missing layers keep the pack default.
//! - Mixing parameters (`CPlugSoundEngine` / `CPlugSoundEngineComponent`: fade, pitch, volume,
//!   `max_rpm`) stay unchanged from the vehicle's `.SoundEngine.Gbx`.

use std::fs::File;
use std::io::{BufReader, Cursor, Read, Seek};
use std::path::Path;
use std::sync::Arc;

use zip::ZipArchive;

use crate::bank::{LOOP_FADE_S, Role, SoundBank, role_of};
use crate::pcm::{self, Pcm};

const ROLES: [(Role, &str); 6] = [
    (Role::Idle, "EngineIdle"),
    (Role::Low, "EngineLow"),
    (Role::Mid, "EngineMid"),
    (Role::Fast, "EngineFast"),
    (Role::Rev, "EngineRev"),
    (Role::Rev2, "EngineRev2"),
];

fn role_index(role: Role) -> usize {
    match role {
        Role::Idle => 0,
        Role::Low => 1,
        Role::Mid => 2,
        Role::Fast => 3,
        Role::Rev => 4,
        Role::Rev2 => 5,
    }
}

fn match_role(entry_name: &str) -> Option<Role> {
    let base = entry_name.rsplit(['/', '\\']).next()?;
    let (stem, ext) = base.rsplit_once('.')?;
    if !ext.eq_ignore_ascii_case("wav") && !ext.eq_ignore_ascii_case("ogg") {
        return None;
    }
    ROLES
        .iter()
        .find(|(_, expected)| stem.eq_ignore_ascii_case(expected))
        .map(|(role, _)| *role)
}

/// Community skin ZIPs occasionally carry mismatched CRC32 metadata in central/local headers
/// (same tolerance as `tmf-skin::body::read_entry`).
fn read_entry_crc_tolerant<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
    index: usize,
) -> Result<(String, Vec<u8>), String> {
    let mut entry = archive.by_index(index).map_err(|e| e.to_string())?;
    let name = entry.name().to_string();
    let size = usize::try_from(entry.size()).map_err(|_| format!("{name}: entry too large"))?;
    let mut buf = Vec::with_capacity(size);
    match entry.read_to_end(&mut buf) {
        Ok(_) => Ok((name, buf)),
        Err(_) if buf.len() == size => Ok((name, buf)),
        Err(err) => Err(format!("{name}: {err}")),
    }
}

fn decode_skin_loop(name: &str, bytes: &[u8]) -> Result<Arc<Pcm>, String> {
    let pcm = pcm::decode_any(name, bytes)?;
    let fade = (LOOP_FADE_S * pcm.rate as f32) as usize;
    Ok(Arc::new(pcm.into_loop(fade).centered()))
}

impl SoundBank {
    /// Replaces matching engine layers from a skin ZIP file on disk.
    /// Returns how many layers were replaced; layers without a valid override stay unchanged.
    pub fn apply_skin_engine(&mut self, zip_path: &Path) -> Result<usize, String> {
        let file = File::open(zip_path).map_err(|e| format!("{}: {e}", zip_path.display()))?;
        self.apply_skin_engine_reader(BufReader::new(file))
    }

    /// Replaces matching engine layers from an in-memory skin ZIP buffer.
    pub fn apply_skin_engine_bytes(&mut self, zip_bytes: &[u8]) -> Result<usize, String> {
        self.apply_skin_engine_reader(Cursor::new(zip_bytes))
    }

    /// Replaces matching engine layers from any seekable ZIP stream.
    pub fn apply_skin_engine_reader<R: Read + Seek>(&mut self, reader: R) -> Result<usize, String> {
        let mut archive = ZipArchive::new(reader).map_err(|e| e.to_string())?;
        let mut candidates: [Vec<usize>; 6] = Default::default();
        for index in 0..archive.len() {
            let Ok(entry) = archive.by_index_raw(index) else {
                continue;
            };
            if entry.is_dir() {
                continue;
            }
            if let Some(role) = match_role(entry.name()) {
                candidates[role_index(role)].push(index);
            }
        }

        let mut decoded: [Option<Arc<Pcm>>; 6] = Default::default();
        let mut attempted = [false; 6];
        let mut replaced = 0usize;

        for layer in &mut self.engine {
            let Some(role) = layer.comp.sample.as_deref().and_then(role_of) else {
                continue;
            };
            let idx = role_index(role);
            if !attempted[idx] {
                attempted[idx] = true;
                for &entry_index in &candidates[idx] {
                    match read_entry_crc_tolerant(&mut archive, entry_index)
                        .and_then(|(name, bytes)| decode_skin_loop(&name, &bytes).map(|p| (name, p)))
                    {
                        Ok((name, pcm)) => {
                            self.notes.push(format!(
                                "skin engine {}: {}",
                                layer.comp.sample.as_deref().unwrap_or("?"),
                                name
                            ));
                            decoded[idx] = Some(pcm);
                            break;
                        }
                        Err(err) => {
                            self.notes.push(format!("skin engine skipped: {err}"));
                        }
                    }
                }
            }
            if let Some(pcm) = &decoded[idx] {
                layer.pcm = Arc::clone(pcm);
                replaced += 1;
            }
        }

        Ok(replaced)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::OfflineEngine;
    use crate::desc::Component;
    use crate::bank::Layer;
    use std::io::Write;
    use tmf_scene::{CarState, SimSnapshot};
    use zip::CompressionMethod;
    use zip::write::SimpleFileOptions;

    fn make_pcm_wav(rate: u32, channels: u16, freq_hz: f32, amp: i16, samples: usize) -> Vec<u8> {
        let mut raw = Vec::with_capacity(samples * usize::from(channels) * 2);
        for i in 0..samples {
            let t = i as f32 / rate as f32;
            let s = ((t * freq_hz * std::f32::consts::TAU).sin() * f32::from(amp)) as i16;
            for _ in 0..channels {
                raw.extend_from_slice(&s.to_le_bytes());
            }
        }
        let mut v = b"RIFF".to_vec();
        v.extend_from_slice(&(36 + raw.len() as u32).to_le_bytes());
        v.extend_from_slice(b"WAVEfmt ");
        v.extend_from_slice(&16u32.to_le_bytes());
        v.extend_from_slice(&1u16.to_le_bytes());
        v.extend_from_slice(&channels.to_le_bytes());
        v.extend_from_slice(&rate.to_le_bytes());
        v.extend_from_slice(&(rate * u32::from(channels) * 2).to_le_bytes());
        v.extend_from_slice(&(channels * 2).to_le_bytes());
        v.extend_from_slice(&16u16.to_le_bytes());
        v.extend_from_slice(b"data");
        v.extend_from_slice(&(raw.len() as u32).to_le_bytes());
        v.extend_from_slice(&raw);
        v
    }

    fn make_float_wav(rate: u32) -> Vec<u8> {
        let mut v = b"RIFF".to_vec();
        v.extend_from_slice(&40u32.to_le_bytes());
        v.extend_from_slice(b"WAVEfmt ");
        v.extend_from_slice(&16u32.to_le_bytes());
        v.extend_from_slice(&3u16.to_le_bytes());
        v.extend_from_slice(&1u16.to_le_bytes());
        v.extend_from_slice(&rate.to_le_bytes());
        v.extend_from_slice(&(rate * 4).to_le_bytes());
        v.extend_from_slice(&4u16.to_le_bytes());
        v.extend_from_slice(&32u16.to_le_bytes());
        v.extend_from_slice(b"data");
        v.extend_from_slice(&4u32.to_le_bytes());
        v.extend_from_slice(&0.5f32.to_le_bytes());
        v
    }

    fn make_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let buf = Cursor::new(Vec::new());
        let mut zw = zip::ZipWriter::new(buf);
        let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        for (name, data) in entries {
            zw.start_file(*name, opts).unwrap();
            zw.write_all(data).unwrap();
        }
        zw.finish().unwrap().into_inner()
    }

    fn test_bank() -> SoundBank {
        let roles = [
            ("SportCarEngineIdle.wav", [0.0, 0.0, 1200.0, 2200.0]),
            ("SportCarEngineLow.wav", [1000.0, 2000.0, 4000.0, 5200.0]),
            ("SportCarEngineMid.wav", [3500.0, 4800.0, 7500.0, 8800.0]),
            ("SportCarEngineFast.wav", [6500.0, 8000.0, 14000.0, 15000.0]),
        ];
        let base_pcm = Arc::new(Pcm {
            rate: 22050,
            frames: vec![[0.1, 0.1]; 2000],
        });
        let engine = roles
            .into_iter()
            .map(|(sample, fade)| Layer {
                comp: Component {
                    sample: Some(sample.to_string()),
                    flags: 0,
                    volume: 0.75,
                    fade,
                    pitch: [0.8, 1.4],
                    pitch_range: [1000.0, 9000.0],
                },
                pcm: Arc::clone(&base_pcm),
            })
            .collect();
        SoundBank {
            environment: "Stadium".into(),
            engine,
            max_rpm: 11000.0,
            ..Default::default()
        }
    }

    #[test]
    fn partial_and_case_insensitive_replacement_keeps_component_params() {
        let mut bank = test_bank();
        let idle_wav = make_pcm_wav(44100, 1, 220.0, 16000, 4410);
        let fast_wav = make_pcm_wav(44100, 2, 440.0, 12000, 4410);
        let horn_wav = make_pcm_wav(22050, 1, 330.0, 8000, 1000);
        let decoy_wav = make_pcm_wav(22050, 1, 550.0, 8000, 1000);

        let zip_bytes = make_zip(&[
            ("eNgInEiDlE.wAv", &idle_wav),
            ("Audio/EngineFast.WAV", &fast_wav),
            ("Horn.wav", &horn_wav),
            ("ExtraEngineLow.wav", &decoy_wav),
            ("EngineRev.wav", &decoy_wav),
        ]);

        let replaced = bank.apply_skin_engine_bytes(&zip_bytes).unwrap();
        assert_eq!(replaced, 2, "only Idle and Fast should be replaced");

        assert_eq!(bank.engine[0].pcm.rate, 44100);
        assert_eq!(bank.engine[0].comp.sample.as_deref(), Some("SportCarEngineIdle.wav"));
        assert_eq!(bank.engine[0].comp.fade, [0.0, 0.0, 1200.0, 2200.0]);
        assert_eq!(bank.engine[0].comp.volume, 0.75);

        assert_eq!(bank.engine[1].pcm.rate, 22050, "Low must remain default");
        assert_eq!(bank.engine[1].pcm.frames[0], [0.1, 0.1]);

        assert_eq!(bank.engine[2].pcm.rate, 22050, "Mid must remain default");
        assert_eq!(bank.engine[3].pcm.rate, 44100, "Fast must be replaced");
    }

    #[test]
    fn float_wav_falls_through_or_leaves_default() {
        let mut bank = test_bank();
        let bad_wav = make_float_wav(44100);
        let good_wav = make_pcm_wav(48000, 1, 200.0, 10000, 4800);
        let zip_bytes = make_zip(&[
            ("EngineIdle.wav", &bad_wav),
            ("EngineIdle.WAV", &good_wav),
            ("EngineMid.wav", &bad_wav),
        ]);

        let replaced = bank.apply_skin_engine_bytes(&zip_bytes).unwrap();
        assert_eq!(replaced, 1, "Idle falls through to second valid entry; Mid stays default");
        assert_eq!(bank.engine[0].pcm.rate, 48000);
        assert_eq!(bank.engine[2].pcm.rate, 22050);
        assert!(bank.notes.iter().any(|n| n.contains("skipped")));
    }

    #[test]
    fn crc_mismatch_in_zip_is_tolerated() {
        let mut bank = test_bank();
        let low_wav = make_pcm_wav(22050, 1, 150.0, 12000, 2205);
        let mut zip_bytes = make_zip(&[("EngineLow.wav", &low_wav)]);

        // Corrupt the CRC32 in both local file header (offset 14) and central directory header.
        let cd_pos = zip_bytes
            .windows(4)
            .rposition(|w| w == b"PK\x01\x02")
            .unwrap();
        zip_bytes[14] ^= 0xff;
        zip_bytes[cd_pos + 16] ^= 0xff;

        let replaced = bank.apply_skin_engine_bytes(&zip_bytes).unwrap();
        assert_eq!(replaced, 1);
        assert_ne!(bank.engine[1].pcm.frames[0], [0.1, 0.1]);
    }

    #[test]
    fn offline_engine_renders_replaced_audio() {
        let base = test_bank();
        let mut custom = base.clone();
        let idle_wav = make_pcm_wav(22050, 1, 440.0, 24000, 4410);
        let zip_bytes = make_zip(&[("EngineIdle.wav", &idle_wav)]);
        assert_eq!(custom.apply_skin_engine_bytes(&zip_bytes).unwrap(), 1);

        let mut eng_base = OfflineEngine::from_bank(base, 44100);
        let mut eng_custom = OfflineEngine::from_bank(custom, 44100);

        let snap = SimSnapshot {
            car: CarState {
                rpm: 900.0,
                gear: 1,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut out_base = Vec::new();
        let mut out_custom = Vec::new();
        eng_base.update(&snap);
        eng_custom.update(&snap);
        eng_base.render(512, &mut out_base);
        eng_custom.render(512, &mut out_custom);

        assert_eq!(out_base.len(), 1024);
        assert_ne!(out_base, out_custom);
    }

    #[test]
    #[ignore = "requires local game packs and copied test skin ZIPs"]
    fn real_skin_zips_replace_stadium_and_speed_banks() {
        let packs = tmf_paths::find_packs(None).expect("Packs not found");
        let set = tmf_pak::PackSet::open(&packs).expect("PackSet::open");
        let stadium = SoundBank::load(&set, "Stadium").expect("Stadium SoundBank");
        let speed = SoundBank::load(&set, "Speed").expect("Speed SoundBank");

        let zip_dir = std::path::PathBuf::from(std::env::var_os("TMF_MOTORTON_ZIPS").expect("TMF_MOTORTON_ZIPS"));
        let mut paths: Vec<_> = std::fs::read_dir(&zip_dir)
            .expect("test zip dir")
            .filter_map(|e| e.ok().map(|x| x.path()))
            .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("zip")))
            .collect();
        paths.sort();
        assert!(!paths.is_empty(), "no zip files found");

        let mut skins_with_engine = 0usize;
        for path in paths {
            let mut b1 = stadium.clone();
            let n1 = b1.apply_skin_engine(&path).expect("apply Stadium skin");
            let mut b2 = speed.clone();
            let n2 = b2.apply_skin_engine(&path).expect("apply Speed skin");
            if n1 > 0 {
                skins_with_engine += 1;
                assert!(n2 <= n1 && n2 >= 4.min(n1), "Speed has 4 layers, Stadium has 6");
            } else {
                assert_eq!(n2, 0);
            }
        }
        assert!(skins_with_engine > 0);
    }
}
