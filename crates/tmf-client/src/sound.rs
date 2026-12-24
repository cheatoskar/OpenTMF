//! Sound via tmf-audio. Never opened in automated runs (the user sits at the machine).

use std::time::Duration;

use crate::sim_thread::StartPhase;
use tmf_audio::{AudioEngine, Controls, MusicSource, Standing, Volumes};
use tmf_scene::SimSnapshot;
use tmf_ui::settings::Audio;

/// Whether to open an audio device at all.
pub fn wanted(settings: &Audio, agent_run: bool, disabled_by_arg: bool) -> bool {
    settings.enabled && !agent_run && !disabled_by_arg
}

/// Loads the environment's sounds without opening a device, so a skin can still replace engine layers.
pub fn load_bank(set: &tmf_pak::PackSet, env_pack: &str) -> Result<tmf_audio::SoundBank, String> {
    tmf_audio::SoundBank::load(set, env_pack)
}

pub fn open_bank(bank: tmf_audio::SoundBank, device: Option<&str>) -> Result<AudioEngine, String> {
    AudioEngine::from_bank_on(bank, device)
}

/// The music of a race: the track's own file (`tmf_gbx::custom_music(..).path`, chunk `0x03043024`) when it
/// exists as an `.ogg`, else the next of the player's own songs, else one of the environment's race tracks chosen by
/// `seed` (e.g. a hash of the track UID). Reads the music folders: call it once per song, not per frame.
pub fn race_music(
    set: &tmf_pak::PackSet,
    env_pack: &str,
    custom_path: Option<&str>,
    own: &mut tmf_audio::music::OwnMusic,
    seed: u64,
) -> Option<MusicSource> {
    // A track's music downloaded from its address lies in our own folder.
    let roots: Vec<_> = tmf_paths::user_dirs().into_iter().chain(tmf_paths::downloads_dir()).collect();
    tmf_audio::music::track_music(set, custom_path, &roots)
        .or_else(|| own.next())
        .or_else(|| tmf_audio::music::pick_race_music(set, env_pack, None, &[], seed))
}

/// Surface under the car for the rolling loops: the one most wheels with contact stand on.
/// `None` without contact or when the simulation does not report the ground.
pub fn dominant_surface(ground: &[(u16, bool); 4], contact: &[bool; 4]) -> Option<u8> {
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

/// Volumes after muting: the engine is silent in the pause, everything when the window is in the background.
pub fn effective_volumes(a: &Audio, paused: bool, focused: bool) -> Volumes {
    // An Android app in the background must stay silent whatever the setting says.
    let master = if !focused && (a.mute_in_background || cfg!(target_os = "android")) { 0.0 } else { a.master };
    Volumes { master, engine: if paused { 0.0 } else { a.engine }, effects: a.effects, music: a.music }
}

/// (effects, music) gain of the menu sounds and music.
pub fn ui_gains(a: &Audio, focused: bool) -> (f32, f32) {
    if !a.enabled {
        return (0.0, 0.0);
    }
    let v = effective_volumes(a, false, focused);
    (v.master * v.effects, v.master * v.music)
}

pub fn apply_ui_volumes(u: &mut tmf_audio::UiSounds, a: &Audio, focused: bool) {
    let (effects, music) = ui_gains(a, focused);
    u.set_volume(effects);
    u.set_music_volume(music);
}

/// Countdown number for the sound events: 3, 2, 1 while counting, 0 at "go". The tones change with the digit
/// (analysis of the original executable: three equal thirds of the countdown, sounds 0x1e, 0x1d, 0x1c), so with
/// 2500 ms they start at 0, 833 and 1667 ms.
pub fn countdown_number(phase: StartPhase, total: Duration) -> Option<u8> {
    match phase {
        StartPhase::Counting(d) => Some(crate::countdown_digit(total, d)),
        StartPhase::Running => Some(0),
        StartPhase::Waiting => None,
    }
}

pub struct Sound {
    engine: AudioEngine,
    last_tick: Option<u64>,
    turbo: u8,
    turbo_tick: Option<u64>,
    last_count: Option<u8>,
    applied: Option<Volumes>,
    weather: tmf_audio::weather::Director,
}

impl Sound {
    pub fn new(engine: AudioEngine) -> Sound {
        Sound { engine, last_tick: None, turbo: 0, turbo_tick: None, last_count: None, applied: None, weather: Default::default() }
    }

    pub fn set_volumes(&mut self, v: Volumes) {
        if self.applied != Some(v) {
            self.engine.set_volumes(v);
            self.applied = Some(v);
        }
    }

    #[cfg_attr(not(target_os = "android"), allow(dead_code))]
    pub fn set_paused(&self, paused: bool) {
        self.engine.set_paused(paused);
    }

    /// TMVS weather sound, once per shown frame (not per split-screen view): `weather` from
    /// `SceneRenderer::tmvs_weather`. In the pause the race stays on screen, so it goes on there, as in TMVS.
    pub fn weather(&mut self, weather: Option<(tmf_render::shaderpack::TmvsValues, f32)>, dt: f32, audible: bool) {
        let (values, time) = weather.map_or((None, 0.0), |(v, t)| (Some(v), t));
        self.weather.update(&mut self.engine, values.as_ref(), time, dt, audible);
    }

    /// Time difference of the next checkpoint to the reference run (ghost or personal best) in ms, negative =
    /// faster; `None` without a reference. Selects the "ahead"/"late" checkpoint sound; set it before the
    /// frame in which the checkpoint is passed (the HUD computes the same number for its delta display).
    pub fn set_checkpoint_delta(&mut self, delta_ms: Option<i64>) {
        self.engine.set_checkpoint_standing(Standing::from_delta_ms(delta_ms));
    }

    /// Per-wheel slip of the physics (`Simulation::wheel_slip`), call right before `update` with the same frame's
    /// value; `None` falls back to the plain slipping flag of `wheel_ground`.
    #[allow(dead_code)]
    pub fn set_wheel_slip(&mut self, slip: Option<&[tmf_scene::WheelSlip; 4]>) {
        match slip {
            Some(s) => self.engine.set_wheel_slip(s),
            None => self.engine.clear_wheel_slip(),
        }
    }

    /// Turbo state of the frame (`Frame::turbo`), call right before `update`: the original plays its turbo sound
    /// whenever the turbo type changes to another active type (analysis of the original executable, FV source).
    pub fn set_turbo(&mut self, turbo: Option<u8>, tick: u64) {
        let now = turbo.unwrap_or(0);
        if self.turbo_tick == Some(tick) {
            return;
        }
        // A restart or respawn rewinds the tick: the state is taken over without a sound.
        let rewound = self.turbo_tick.is_some_and(|t| tick < t);
        if !rewound && turbo_starts(self.turbo, now) {
            self.engine.turbo();
        }
        self.turbo = now;
        self.turbo_tick = Some(tick);
    }

    /// Horn key pressed (key-down edge only).
    #[allow(dead_code)]
    pub fn horn(&mut self) {
        self.engine.horn();
    }

    pub fn kart(&mut self, k: &crate::modes::Noise) {
        self.engine.kart(k.sound, k.gain, k.pan, k.pitch);
    }

    /// Feeds the MediaTracker frame of the running clip (`tmf_media::evaluate`) every frame; `media_stop` when it ends.
    #[allow(dead_code)]
    pub fn media_frame(&mut self, frame: &tmf_audio::MediaFrame<'_>) {
        self.engine.media_frame(frame);
    }

    #[allow(dead_code)]
    pub fn media_stop(&mut self) {
        self.engine.media_stop();
    }

    /// Once per frame; `controls` only when driving live.
    pub fn update(&mut self, snap: &SimSnapshot, ground: Option<&[(u16, bool); 4]>, controls: Option<Controls>, phase: StartPhase, countdown: Duration) {
        match ground {
            Some(g) => {
                self.engine.set_wheels(g, &snap.car.wheel_contact);
                if let Some(id) = dominant_surface(g, &snap.car.wheel_contact) {
                    self.engine.set_surface(id);
                }
            }
            None => self.engine.clear_wheels(),
        }
        let n = countdown_number(phase, countdown);
        if n != self.last_count {
            // "Go" only after a countdown was heard, not when joining a running race.
            if let Some(n) = n.filter(|&n| n > 0 || self.last_count.is_some_and(|c| c > 0)) {
                self.engine.countdown(n);
            }
            self.last_count = n;
        }
        if self.last_tick != Some(snap.tick) {
            self.last_tick = Some(snap.tick);
            // Checkpoints of 3D tracks are silent, laps are not.
            let quiet = crate::track3d::running().then(|| SimSnapshot { checkpoints_collected: 0, ..snap.clone() });
            self.engine.update_with_controls(quiet.as_ref().unwrap_or(snap), controls);
        }
    }
}

impl Sound {
    /// Split screen: cars whose loops sound (player 1 is car 0).
    pub fn set_cars(&mut self, n: usize) {
        self.engine.set_cars(n);
    }

    pub fn set_car_mix(&mut self, k: usize, gain: f32, pan: f32) {
        self.engine.set_car_mix(k, gain, pan);
    }

    /// Split screen: the loops of car `k` (> 0) from that player's frame; its events stay silent.
    pub fn update_car(
        &mut self,
        k: usize,
        snap: &SimSnapshot,
        ground: Option<&[(u16, bool); 4]>,
        slip: Option<&[tmf_scene::WheelSlip; 4]>,
        controls: Option<Controls>,
    ) {
        match ground {
            Some(g) => {
                self.engine.set_car_wheels(k, g, &snap.car.wheel_contact);
                if let Some(id) = dominant_surface(g, &snap.car.wheel_contact) {
                    self.engine.set_car_surface(k, id);
                }
            }
            None => self.engine.clear_car_wheels(k),
        }
        self.engine.set_car_wheel_slip(k, slip);
        self.engine.update_car(k, snap, controls);
    }
}

/// The turbo sound starts when an active turbo type replaces another state (none, or turbo by turbo2).
fn turbo_starts(prev: u8, now: u8) -> bool {
    now != 0 && now != prev
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn turbo_sound_starts_on_a_change_to_an_active_type() {
        assert!(turbo_starts(0, 1));
        assert!(turbo_starts(0, 2));
        assert!(turbo_starts(1, 2));
        assert!(!turbo_starts(1, 1));
        assert!(!turbo_starts(2, 0));
        assert!(!turbo_starts(0, 0));
    }

    #[test]
    fn never_opens_in_agent_runs_or_when_off() {
        let on = Audio::default();
        assert!(wanted(&on, false, false));
        assert!(!wanted(&on, true, false));
        assert!(!wanted(&on, false, true));
        let off = Audio { enabled: false, ..Audio::default() };
        assert!(!wanted(&off, false, false));
    }

    #[test]
    fn pause_mutes_engine_and_background_mutes_all() {
        let a = Audio::default();
        let v = effective_volumes(&a, true, true);
        assert_eq!(v.engine, 0.0);
        assert_eq!(v.master, a.master);
        assert_eq!(effective_volumes(&a, false, false).master, 0.0);
        let keep = Audio { mute_in_background: false, ..Audio::default() };
        assert_eq!(effective_volumes(&keep, false, false).master, keep.master);
    }

    #[test]
    fn menu_sounds_and_music_silent_in_background() {
        let a = Audio::default();
        assert_eq!(ui_gains(&a, false), (0.0, 0.0));
        let (fx, music) = ui_gains(&a, true);
        assert!(fx > 0.0 && music > 0.0);
        assert_eq!(ui_gains(&Audio { enabled: false, ..Audio::default() }, true), (0.0, 0.0));
    }

    #[test]
    fn surface_is_where_most_wheels_with_contact_stand() {
        let g = [(6, false), (6, false), (16, false), (u16::MAX, false)];
        assert_eq!(dominant_surface(&g, &[true, true, true, false]), Some(6));
        assert_eq!(dominant_surface(&g, &[false, false, true, false]), Some(16));
        assert_eq!(dominant_surface(&g, &[false; 4]), None);
        assert_eq!(dominant_surface(&[(u16::MAX, false); 4], &[true; 4]), None);
    }

    #[test]
    fn countdown_numbers() {
        let total = Duration::from_millis(2500);
        let at = |elapsed: u64| countdown_number(StartPhase::Counting(total - Duration::from_millis(elapsed)), total);
        assert_eq!(at(0), Some(3));
        // Before the fix the "2" came at 500 ms, still under the 1.11 s long "3".
        assert_eq!(at(600), Some(3));
        assert_eq!(at(834), Some(2));
        assert_eq!(at(1666), Some(2));
        assert_eq!(at(1667), Some(1));
        assert_eq!(at(2490), Some(1));
        assert_eq!(countdown_number(StartPhase::Running, total), Some(0));
        assert_eq!(countdown_number(StartPhase::Waiting, total), None);
    }
}
