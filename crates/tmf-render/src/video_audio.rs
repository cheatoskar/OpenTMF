//! Sound track of a replay video: the live mixer (`tmf-audio`) driven offline by the replay's
//! physics ticks, plus the race music, mixed without an output device (never played through speakers).
//!
//! The track is what the client would play while watching the replay: engine, wheels, surface, events
//! (checkpoint, finish, respawn, impact, turbo), the horn presses recorded in the replay, and the
//! environment's race music at the master x music volume of the settings.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use tmf_audio::music::{self, MusicTrack};
use tmf_audio::{OfflineEngine, SoundBank, Volumes};
use tmf_scene::{SimSnapshot, WheelSlip};
use tmf_video::AudioTrack;

pub const SAMPLE_RATE: u32 = 48_000;
/// The mixer is fed once per physics tick, as in the live client.
const STEP_S: f64 = 0.01;

/// Physics state after one 10 ms tick, as far as the sound depends on it.
#[derive(Clone, Debug)]
pub struct AudioTick {
    pub snap: SimSnapshot,
    pub ground: Option<[(u16, bool); 4]>,
    pub slip: Option<[WheelSlip; 4]>,
    pub turbo: Option<u8>,
}

impl AudioTick {
    pub fn new(mut snap: SimSnapshot, ground: Option<[(u16, bool); 4]>, slip: Option<[WheelSlip; 4]>, turbo: Option<u8>) -> Self {
        // Only the sound needs the snapshot, and it never reads the collision bodies.
        snap.car_ellipsoids = Vec::new();
        Self { snap, ground, slip, turbo }
    }
}

pub struct AudioPlan<'a> {
    pub ticks: &'a [AudioTick],
    pub packs: &'a Path,
    pub replay: &'a Path,
    /// Skin zip of the replay: its own engine layers replace the environment's.
    pub skin: Option<&'a Path>,
    /// WAV/OGG bytes of the horn that replaces the environment's.
    pub horn: Option<Vec<u8>>,
    pub volumes: Volumes,
    pub music: bool,
    /// The MediaTracker clip that is shown: its sound blocks play, its volumes hold for the music and the game's sounds.
    pub clip: Option<&'a tmf_gbx::mediatracker::Clip>,
    /// TMVS values of the video's shader pack: its weather sound goes in too (TMVS audio.cpp:479 `exportBegin`).
    pub weather: Option<tmf_shaderpack::TmvsValues>,
}

/// Pack name of the environment a replay or track was made for (the sound banks are named like it).
pub fn pack_environment(file: &Path) -> &'static str {
    let env = std::fs::read(file)
        .ok()
        .and_then(|b| tmf_mood::ident::ident_of_file(&b).ok())
        .map(|i| i.environment.to_ascii_lowercase());
    match env.as_deref() {
        Some("speed" | "desert") => "Speed",
        Some("alpine" | "snow") => "Alpine",
        Some("rally") => "Rally",
        Some("island") => "Island",
        Some("coast") => "Coast",
        Some("bay") => "Bay",
        _ => "Stadium",
    }
}

/// Same seed the client picks the race music with (hash of the file path), so a video has the music
/// the viewer hears when watching that replay.
fn music_seed(path: &Path) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    Some(path).hash(&mut h);
    h.finish()
}

/// Index of the tick whose state the sound has at video time `t_s`. The picture of time `t` shows the
/// pose 10 to 20 ms later (poses come every 20 ms), so the sound takes the tick after the one that ended at `t`.
pub fn tick_at(t_s: f64, ticks: usize) -> usize {
    ((t_s / STEP_S + 1e-6).floor().max(0.0) as usize + 1).min(ticks.saturating_sub(1))
}

/// Surface under the car for the rolling loops: the one most wheels with contact stand on.
fn dominant_surface(ground: &[(u16, bool); 4], contact: &[bool; 4]) -> Option<u8> {
    let mut best: Option<(u8, usize)> = None;
    for (i, &(id, _)) in ground.iter().enumerate() {
        let Ok(id) = u8::try_from(id) else { continue };
        if !contact[i] {
            continue;
        }
        let n = (0..4).filter(|&j| contact[j] && ground[j].0 == u16::from(id)).count();
        if best.is_none_or(|(_, m)| n > m) {
            best = Some((id, n));
        }
    }
    best.map(|(id, _)| id)
}

/// The turbo sound starts when an active turbo type replaces another state (turbo enabling of the car).
fn turbo_starts(prev: u8, now: u8) -> bool {
    now != 0 && now != prev
}

fn horn_presses(replay: &Path) -> Vec<i64> {
    tmf_replay::ReplayFile::read_path(replay).ok().and_then(|f| f.ghost.inputs).map(|i| i.horn_presses()).unwrap_or_default()
}

/// Mixes `duration_s` seconds of the replay starting at `start_s` (race time) to stereo f32.
pub fn mix(plan: &AudioPlan<'_>, start_s: f64, duration_s: f64) -> Result<AudioTrack, String> {
    let set = tmf_pak::PackSet::open(plan.packs).map_err(|e| format!("packs: {e}"))?;
    let env = pack_environment(plan.replay);
    let mut bank = SoundBank::load(&set, env)?;
    if let Some(zip) = plan.skin {
        match bank.apply_skin_engine(zip) {
            Ok(n) => println!("Skin engine sound {} ({n} layers)", zip.display()),
            Err(e) => eprintln!("Skin-Motorton {}: {e}", zip.display()),
        }
    }
    let mut engine = OfflineEngine::from_bank(bank, SAMPLE_RATE);
    engine.set_volumes(plan.volumes);
    if let Some(h) = &plan.horn
        && let Err(e) = engine.set_custom_horn(h)
    {
        eprintln!("Horn: {e}");
    }
    let mut weather = tmf_audio::weather::Director::default();
    let rain = plan.weather.filter(|v| v.any() && v.get("WeatherSound") > 0.0);
    if let Some(v) = &rain {
        engine.begin_weather(&mut weather, v)?;
    }
    if plan.clip.is_some() {
        let roots = tmf_media::files::roots(&tmf_paths::user_dirs_for(Some(plan.packs)), Some(&tmf_paths::game_dir_of(plan.packs)));
        engine.set_media_reader(move |p| std::fs::read(tmf_media::files::locate(p, &roots)?).ok());
    }
    let clip_at = |t: f64| plan.clip.map(|c| tmf_media::evaluate(c, t as f32, &tmf_media::Context { player: None, follow_targets: false }));
    let horns = horn_presses(plan.replay);
    let silent_engine = Volumes { engine: 0.0, ..plan.volumes };
    let (mut last, mut prev_turbo, mut horn_ms, mut ended) = (None::<usize>, 0u8, i64::MIN, false);
    let mut out = engine.render_timeline(start_s, duration_s, STEP_S, |t, c| {
        // The renderer's clock is the video time too (`VideoSource`), so thunder follows the flashes in the picture.
        if let Some(v) = &rain {
            weather.update(c, Some(v), t as f32, STEP_S as f32, true);
        }
        if let Some(f) = clip_at(t) {
            c.media_frame(&f);
        }
        let Some(end) = plan.ticks.len().checked_sub(1) else { return };
        // After the run's last state the car is gone: no engine droning on (finish and respawn tones still ring out).
        if !ended && t > (end + 1) as f64 * STEP_S {
            ended = true;
            c.set_volumes(silent_engine);
        }
        if ended {
            return;
        }
        let to = tick_at(t, plan.ticks.len());
        for k in last.map_or(to, |l| l + 1)..=to {
            let tick = &plan.ticks[k];
            match &tick.ground {
                Some(g) => {
                    c.set_wheels(g, &tick.snap.car.wheel_contact);
                    if let Some(id) = dominant_surface(g, &tick.snap.car.wheel_contact) {
                        c.set_surface(id);
                    }
                }
                None => c.clear_wheels(),
            }
            match &tick.slip {
                Some(s) => c.set_wheel_slip(s),
                None => c.clear_wheel_slip(),
            }
            let now = tick.turbo.unwrap_or(0);
            if turbo_starts(prev_turbo, now) {
                c.turbo();
            }
            prev_turbo = now;
            c.update_with_controls(&tick.snap, None);
            let ms = tick.snap.race_time_ms as i64;
            if horns.iter().any(|&h| h > horn_ms && h <= ms) {
                c.horn();
            }
            horn_ms = ms;
        }
        last = Some(to);
    });
    drop(engine);
    if plan.music && plan.volumes.music > 0.0 {
        match race_music(&set, env, plan) {
            Ok(Some(track)) => {
                let own = plan.volumes.master * plan.volumes.music;
                add_music(&mut out, &track, |t| own * clip_at(start_s + t).and_then(|f| f.volumes).map_or(1.0, |v| v.music));
            }
            Ok(None) => println!("No race music found"),
            Err(e) => eprintln!("Music: {e}"),
        }
    }
    for s in &mut out {
        *s = s.clamp(-1.0, 1.0);
    }
    Ok(AudioTrack::stereo(SAMPLE_RATE, out))
}

fn race_music(set: &tmf_pak::PackSet, env: &str, plan: &AudioPlan<'_>) -> Result<Option<Arc<MusicTrack>>, String> {
    let custom = std::fs::read(plan.replay).ok().and_then(|b| tmf_gbx::custom_music(&b).ok().flatten()).map(|m| m.path);
    let src = music::pick_race_music(set, env, custom.as_deref(), &tmf_paths::user_dirs(), music_seed(plan.replay));
    let Some(src) = src else { return Ok(None) };
    println!("Race music: {}", src.name());
    MusicTrack::load(set, &src).map(|t| Some(Arc::new(t)))
}

/// Loops the track from the start with the client's one second fade-in and adds it to `out`; `volume` at a time in seconds
/// from the start of `out`.
fn add_music(out: &mut [f32], track: &Arc<MusicTrack>, volume: impl Fn(f64) -> f32) {
    let (mut control, mut deck) = music::deck(SAMPLE_RATE);
    control.set_volume(1.0);
    control.play(track.clone(), 1.0);
    let mut block = vec![0.0f32; 2 * 480];
    let mut from = volume(0.0);
    for (k, chunk) in out.chunks_mut(block.len()).enumerate() {
        let part = &mut block[..chunk.len()];
        part.fill(0.0);
        deck.render_add(part, 2);
        let to = volume((k + 1) as f64 * 480.0 / f64::from(SAMPLE_RATE));
        let n = part.len() as f32;
        for (i, (o, m)) in chunk.iter_mut().zip(part.iter()).enumerate() {
            *o += *m * (from + (to - from) * (i / 2 * 2) as f32 / n);
        }
        from = to;
    }
}

/// Where the client keeps a horn sound: `GameData\<rel>` next to the packs, `rel` from the profile.
pub fn horn_file(packs: &Path, rel: &str) -> Option<PathBuf> {
    tmf_paths::resolve_ci(&tmf_paths::game_dir_of(packs), &format!("GameData/{}", rel.replace('\\', "/")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sound_takes_the_tick_after_the_one_ending_at_the_frame_time() {
        assert_eq!(tick_at(0.0, 100), 1);
        assert_eq!(tick_at(0.0249, 100), 3);
        assert_eq!(tick_at(0.5, 100), 51);
        assert_eq!(tick_at(5.0, 100), 99);
        assert_eq!(tick_at(0.0, 1), 0);
    }

    #[test]
    fn surface_is_where_most_wheels_with_contact_stand() {
        let g = [(6, false), (6, false), (16, false), (u16::MAX, false)];
        assert_eq!(dominant_surface(&g, &[true, true, true, false]), Some(6));
        assert_eq!(dominant_surface(&g, &[false, false, true, false]), Some(16));
        assert_eq!(dominant_surface(&g, &[false; 4]), None);
    }

    #[test]
    fn turbo_sound_starts_on_a_change_to_an_active_type() {
        assert!(turbo_starts(0, 1) && turbo_starts(1, 2));
        assert!(!turbo_starts(1, 1) && !turbo_starts(2, 0));
    }

    #[test]
    fn music_is_added_looped_with_a_fade_in() {
        let track = Arc::new(MusicTrack { rate: SAMPLE_RATE, frames: vec![[16384, 16384]; 4800] });
        let mut out = vec![0.0f32; 2 * SAMPLE_RATE as usize * 3];
        add_music(&mut out, &track, |t| if t < 2.7 { 1.0 } else { 0.5 });
        let at = |s: f64| out[2 * (s * f64::from(SAMPLE_RATE)) as usize];
        assert!(at(0.05) < 0.1, "{}", at(0.05));
        assert!((at(2.5) - 0.5).abs() < 0.02, "{}", at(2.5));
        assert!((at(2.9) - 0.25).abs() < 0.01, "{}", at(2.9));
    }

    #[test]
    fn environment_names_follow_the_pack_names() {
        assert_eq!(pack_environment(Path::new("does-not-exist.gbx")), "Stadium");
    }
}
