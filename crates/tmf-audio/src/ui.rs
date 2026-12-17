//! The audio stream that lives as long as the client: interface sounds of the menus and the
//! music (menu and race, crossfaded). The race engine (`AudioEngine`) runs on its own stream
//! only while driving.
//!
//! Where the original takes them from:
//! - focus and activation of a control come from its `CControlStyle` (chunk 07017000 field 2 =
//!   focus, chunk 0701700e field 0 = activation): `MenuSelection`/`MenuValid` for almost all
//!   menu styles, `EditorValid` for editor and MediaTracker icons, `fx_selection`/`fx_valid`
//!   (`Menu\Media\audio`) for the painter buttons;
//! - dialogs, track start and score counting are referenced by the interface
//!   (`InterfaceUnited.TMInterface.Gbx`), i.e. played by game code;
//! - `CGameMenuFrame` `updown_sound`/`show_sound` are empty in every menu file.
//!
//! The original has no separate "back" or "error" sound in the menus.

use std::sync::mpsc;
use std::sync::Arc;
use std::thread::JoinHandle;

use cpal::traits::{DeviceTrait, StreamTrait};
use tmf_pak::PackSet;

use crate::music::{self, MusicControl, MusicDeck, MusicSource};
use crate::pcm::{self, Pcm};
use crate::sync::{spsc, AtomicF32, Consumer, Producer};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UiSound {
    /// Focus moved to another control (`MenuSelection`).
    Selection,
    /// A control was activated (`MenuValid`).
    Valid,
    DialogShown,
    DialogHidden,
    /// A track is being started (`MenuStartChallenge`).
    StartChallenge,
    /// Score screen: one step of a counting score (`ScoreIncrease`).
    ScoreIncrease,
    /// Score screen: the total is reached (`ScoreIncreaseTotal`).
    ScoreIncreaseTotal,
    /// Activation in editor and MediaTracker icon styles (`EditorValid`).
    EditorValid,
    /// Focus on a painter button (`fx_selection`).
    PainterSelection,
    /// Activation of a painter button (`fx_valid`).
    PainterValid,
    /// Start of the program, logo (`IntroTrackManiaLogo` = `SonIntro1`).
    Intro1,
    /// Start of the program, zoom (`IntroTrackManiaZoom` = `SonIntro2`).
    Intro2,
    /// End of a match (`EndMatchApplause` = `Applause.ogg`).
    Applause,
    /// Plain finish (`RaceVictoryFinish` = `RaceFinish`).
    Finish,
    /// New personal record (`RaceVictoryNewRecord`).
    NewRecord,
    MedalBronze,
    MedalSilver,
    MedalGold,
    MedalNadeo,
    /// `RaceDefeat` (`RaceRaceDefeat.wav`).
    Defeat,
}

/// Medal of a finished run for [`UiSound::for_result`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResultMedal {
    Bronze,
    Silver,
    Gold,
    Author,
}

impl UiSound {
    /// The jingle for the end of a run: the interface description has one event per outcome
    /// (`RaceVictoryNadeo/Gold/Silver/Bronze`, `RaceVictoryNewRecord`, `RaceVictoryFinish`); a medal wins
    /// over a new record, a record over the plain finish. The order of preference is read from the event
    /// names, the game's own rule was not decoded.
    pub fn for_result(medal: Option<ResultMedal>, new_record: bool) -> UiSound {
        match medal {
            Some(ResultMedal::Author) => UiSound::MedalNadeo,
            Some(ResultMedal::Gold) => UiSound::MedalGold,
            Some(ResultMedal::Silver) => UiSound::MedalSilver,
            Some(ResultMedal::Bronze) => UiSound::MedalBronze,
            None if new_record => UiSound::NewRecord,
            None => UiSound::Finish,
        }
    }

    /// The sound a `CPlugSound` reference stands for (e.g. a control style's
    /// `Interface\Media\Audio\Sound\MenuValid.Sound.gbx`), by file name.
    pub fn from_sound_file(path: &str) -> Option<UiSound> {
        let name = path.rsplit(['\\', '/']).next()?.to_ascii_lowercase();
        let stem = name.strip_suffix(".sound.gbx").unwrap_or(&name);
        Some(match stem {
            "menuselection" => UiSound::Selection,
            "menuvalid" => UiSound::Valid,
            "menudialogdisplayed" => UiSound::DialogShown,
            "menudialoghidden" => UiSound::DialogHidden,
            "menustartchallenge" => UiSound::StartChallenge,
            "scoreincrease" => UiSound::ScoreIncrease,
            "scoreincreasetotal" => UiSound::ScoreIncreaseTotal,
            "editorvalid" => UiSound::EditorValid,
            "fx_selection" => UiSound::PainterSelection,
            "fx_valid" => UiSound::PainterValid,
            "sonintro1" => UiSound::Intro1,
            "sonintro2" => UiSound::Intro2,
            "applause" => UiSound::Applause,
            "racefinish" => UiSound::Finish,
            "racenewrecord" => UiSound::NewRecord,
            "racebronze" => UiSound::MedalBronze,
            "racesilver" => UiSound::MedalSilver,
            "racegold" => UiSound::MedalGold,
            "racenadeo" => UiSound::MedalNadeo,
            "raceracedefeat" => UiSound::Defeat,
            _ => return None,
        })
    }
}

/// Samples in `UiSound` order (what the `*.Sound.gbx` refer to).
const FILES: [&str; 20] = [
    "Interface\\Media\\Audio\\Sound\\Wav\\MenuSelection.wav",
    "Interface\\Media\\Audio\\Sound\\Wav\\MenuValid.wav",
    "Interface\\Media\\Audio\\Sound\\Wav\\MenuDialogDisplayed.wav",
    "Interface\\Media\\Audio\\Sound\\Wav\\MenuDialogHidden.wav",
    "Interface\\Media\\Audio\\Sound\\Wav\\MenuStartChallenge.wav",
    "Interface\\Media\\Audio\\Sound\\Wav\\ScoreIncrease.wav",
    "Interface\\Media\\Audio\\Sound\\Wav\\ScoreIncreaseTotal.wav",
    "Interface\\Media\\Audio\\Sound\\Wav\\EditorValid.wav",
    "Menu\\Media\\audio\\wav\\fx_selection2.wav",
    "Menu\\Media\\audio\\wav\\fx_valid2.wav",
    "Interface\\Media\\Audio\\Sound\\Wav\\SonIntro1.wav",
    "Interface\\Media\\Audio\\Sound\\Wav\\SonIntro2.wav",
    "Interface\\Media\\Audio\\Sound\\Wav\\Applause.ogg",
    "Interface\\Media\\Audio\\Sound\\Wav\\RaceFinish.wav",
    "Interface\\Media\\Audio\\Sound\\Wav\\RaceNewRecord.wav",
    "Interface\\Media\\Audio\\Sound\\Wav\\RaceBronze.wav",
    "Interface\\Media\\Audio\\Sound\\Wav\\RaceSilver.wav",
    "Interface\\Media\\Audio\\Sound\\Wav\\RaceGold.wav",
    "Interface\\Media\\Audio\\Sound\\Wav\\RaceNadeo.wav",
    "Interface\\Media\\Audio\\Sound\\Wav\\RaceRaceDefeat.wav",
];
const VOICES: usize = 8;
const BUFFER_FRAMES: u32 = 256;

/// Decoded samples in `UiSound` order; `None` where a file is missing or unreadable. Each sample is
/// scaled by the volume of its `CPlugSound` file (the original's level) and the engine's trim, so
/// menu sounds sit at the original's distance to the engine.
pub fn load(set: &PackSet) -> Vec<Option<Arc<Pcm>>> {
    let volumes = crate::desc::sound_volumes(set, "Game");
    FILES
        .iter()
        .map(|path| {
            let mut p = set.read(path).ok().and_then(|b| pcm::decode_any(path, &b).ok())?;
            let name = path.rsplit('\\').next().unwrap_or(path).to_ascii_lowercase();
            scale(&mut p, volumes.get(&name).copied().unwrap_or(1.0) * crate::mixer::ENGINE_TRIM);
            Some(Arc::new(p))
        })
        .collect()
}

fn scale(p: &mut Pcm, gain: f32) {
    for f in &mut p.frames {
        f[0] *= gain;
        f[1] *= gain;
    }
}

/// Interface sounds and music on one output stream. Dropping it stops the stream.
pub struct UiSounds {
    events: Producer<u8>,
    volume: Arc<AtomicF32>,
    music: MusicControl,
    stop: Option<mpsc::Sender<bool>>,
    thread: Option<JoinHandle<()>>,
    pub device: String,
    pub sample_rate: u32,
}

impl UiSounds {
    pub fn open(set: &PackSet) -> Result<UiSounds, String> {
        Self::open_on(set, None)
    }

    /// On the output device named `device` (see [`crate::output_devices`]); `None` or an unknown
    /// name means the default device. To switch devices, drop this and open a new one.
    pub fn open_on(set: &PackSet, device: Option<&str>) -> Result<UiSounds, String> {
        let samples = load(set);
        if samples.iter().all(Option::is_none) {
            return Err("no interface sounds in the packs".into());
        }
        let device = device.map(str::to_string);
        let (tx, rx) = spsc(32);
        let volume = Arc::new(AtomicF32::new(1.0));
        let v = volume.clone();
        let (init_tx, init_rx) = mpsc::channel::<Result<(String, u32, MusicControl), String>>();
        let (stop_tx, stop_rx) = mpsc::channel::<bool>();
        let thread = std::thread::Builder::new()
            .name("tmf-ui-sound".into())
            .spawn(move || match start(device.as_deref(), samples, rx, v) {
                Ok((stream, name, rate, music)) => {
                    let _ = init_tx.send(Ok((name, rate, music)));
                    // `true`/`false` pause and resume the stream; a closed channel stops it.
                    while let Ok(paused) = stop_rx.recv() {
                        if paused {
                            let _ = stream.pause();
                        } else {
                            let _ = stream.play();
                        }
                    }
                    drop(stream);
                }
                Err(e) => {
                    let _ = init_tx.send(Err(e));
                }
            })
            .map_err(|e| e.to_string())?;
        let (device, sample_rate, music) = init_rx.recv().map_err(|_| "ui sound thread ended early".to_string())??;
        Ok(UiSounds { events: tx, volume, music, stop: Some(stop_tx), thread: Some(thread), device, sample_rate })
    }

    pub fn play(&mut self, s: UiSound) {
        self.events.push(s as u8);
    }

    /// 0..1, the product of master and effects volume.
    pub fn set_volume(&self, v: f32) {
        self.volume.set(v.clamp(0.0, 1.0));
    }

    /// 0..1, the product of master and music volume.
    pub fn set_music_volume(&mut self, v: f32) {
        self.music.set_volume(v);
    }

    /// Crossfades to `src` (decoded in the background). Repeating the current source is a no-op,
    /// so call it whenever the wanted music may have changed.
    pub fn play_music(&mut self, set: &PackSet, src: &MusicSource, fade_s: f32) -> Result<(), String> {
        self.music.play_source(set, src, fade_s)
    }

    pub fn stop_music(&mut self, fade_s: f32) {
        self.music.stop(fade_s);
    }

    pub fn music(&mut self) -> &mut MusicControl {
        &mut self.music
    }
}

impl UiSounds {
    /// Stops or restarts the output stream (app in the background); music and volumes are kept.
    pub fn set_paused(&self, paused: bool) {
        if let Some(s) = &self.stop {
            let _ = s.send(paused);
        }
    }
}

impl Drop for UiSounds {
    fn drop(&mut self) {
        drop(self.stop.take());
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// Mixes the playing one-shots; resampled by nearest frame (short clicks, no audible difference).
struct OneShots {
    samples: Vec<Option<Arc<Pcm>>>,
    events: Consumer<u8>,
    volume: Arc<AtomicF32>,
    rate: f64,
    /// Sample index and position in source frames.
    voices: [Option<(usize, f64)>; VOICES],
}

impl OneShots {
    fn render(&mut self, out: &mut [f32], channels: usize) {
        while let Some(i) = self.events.pop() {
            let i = usize::from(i);
            if self.samples.get(i).is_some_and(Option::is_some)
                && let Some(slot) = self.voices.iter_mut().find(|v| v.is_none())
            {
                *slot = Some((i, 0.0));
            }
        }
        out.fill(0.0);
        let gain = self.volume.get();
        for voice in &mut self.voices {
            let Some((i, pos)) = voice.as_mut() else { continue };
            let Some(p) = self.samples[*i].as_ref() else { continue };
            let step = f64::from(p.rate) / self.rate;
            for frame in out.chunks_mut(channels.max(1)) {
                let Some(s) = p.frames.get(*pos as usize) else { break };
                for (c, o) in frame.iter_mut().enumerate() {
                    *o += s[c.min(1)] * gain;
                }
                *pos += step;
            }
            if *pos as usize >= p.frames.len() {
                *voice = None;
            }
        }
    }
}

/// What the stream callback runs; also usable offline.
struct Frontend {
    shots: OneShots,
    deck: MusicDeck,
}

impl Frontend {
    fn render(&mut self, out: &mut [f32], channels: usize) {
        self.shots.render(out, channels);
        self.deck.render_add(out, channels);
        for s in out.iter_mut() {
            *s = s.clamp(-1.0, 1.0);
        }
    }
}

fn start(
    device: Option<&str>,
    samples: Vec<Option<Arc<Pcm>>>,
    events: Consumer<u8>,
    volume: Arc<AtomicF32>,
) -> Result<(cpal::Stream, String, u32, MusicControl), String> {
    let device = crate::output_device(device)?;
    let name = device.name().unwrap_or_else(|_| "unknown".into());
    let supported = device.default_output_config().map_err(|e| e.to_string())?;
    let format = supported.sample_format();
    let mut config = supported.config();
    if let cpal::SupportedBufferSize::Range { min, max } = supported.buffer_size() {
        config.buffer_size = cpal::BufferSize::Fixed(BUFFER_FRAMES.clamp(*min, *max));
    }
    let channels = usize::from(config.channels);
    let rate = config.sample_rate.0;
    let (music, deck) = music::deck(rate);
    let shots = OneShots { samples, events, volume, rate: f64::from(rate), voices: [None; VOICES] };
    let mut mix = Frontend { shots, deck };
    let stream = crate::build_stream(&device, &config, format, move |out: &mut [f32]| mix.render(out, channels))?;
    stream.play().map_err(|e| e.to_string())?;
    Ok((stream, name, rate, music))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::music::MusicTrack;

    #[test]
    fn one_shots_play_once_and_scale() {
        let p = Arc::new(Pcm { rate: 100, frames: vec![[0.5, -0.5]; 3] });
        let (mut tx, rx) = spsc(4);
        let volume = Arc::new(AtomicF32::new(0.5));
        let mut m = OneShots { samples: vec![Some(p), None], events: rx, volume, rate: 100.0, voices: [None; VOICES] };
        tx.push(UiSound::Selection as u8);
        tx.push(UiSound::Valid as u8);
        let mut out = vec![0.0; 8];
        m.render(&mut out, 2);
        assert_eq!(out, [0.25, -0.25, 0.25, -0.25, 0.25, -0.25, 0.0, 0.0]);
        m.render(&mut out, 2);
        assert!(out.iter().all(|s| *s == 0.0), "finished, missing sample ignored");
    }

    #[test]
    fn clicks_mix_over_music_with_separate_volumes() {
        let p = Arc::new(Pcm { rate: 100, frames: vec![[0.5, 0.5]; 2] });
        let (mut tx, rx) = spsc(4);
        let shots = OneShots { samples: vec![Some(p)], events: rx, volume: Arc::new(AtomicF32::new(0.4)), rate: 100.0, voices: [None; VOICES] };
        let (mut music, deck) = music::deck(100);
        let mut f = Frontend { shots, deck };
        music.set_volume(0.5);
        music.play(Arc::new(MusicTrack { rate: 100, frames: vec![[16384, 16384]; 100] }), 0.0);
        let mut out = vec![0.0; 2 * 400];
        f.render(&mut out, 2);
        let music_only = out[2 * 399];
        assert!((music_only - 0.25).abs() < 0.01, "{music_only}");
        tx.push(UiSound::Selection as u8);
        let mut out = vec![0.0; 2 * 4];
        f.render(&mut out, 2);
        assert!((out[0] - (music_only + 0.2)).abs() < 0.01, "{}", out[0]);
        assert!((out[2 * 3] - music_only).abs() < 0.01);
    }

    #[test]
    fn scale_applies_the_original_volume() {
        let mut p = Pcm { rate: 100, frames: vec![[1.0, -0.5]; 2] };
        scale(&mut p, 0.25);
        assert_eq!(p.frames, vec![[0.25, -0.125]; 2]);
    }

    #[test]
    fn sound_files_map_to_sounds() {
        assert_eq!(UiSound::from_sound_file("Interface\\Media\\Audio\\Sound\\MenuValid.Sound.gbx"), Some(UiSound::Valid));
        assert_eq!(UiSound::from_sound_file("Menu/Media/audio/fx_selection.Sound.Gbx"), Some(UiSound::PainterSelection));
        assert_eq!(UiSound::from_sound_file("RaceGo.Sound.gbx"), None);
        assert_eq!(FILES.len(), UiSound::Defeat as usize + 1);
        assert_eq!(UiSound::from_sound_file("Interface\\Media\\Audio\\Sound\\SonIntro2.Sound.gbx"), Some(UiSound::Intro2));
        assert_eq!(UiSound::from_sound_file("RaceRaceDefeat.Sound.gbx"), Some(UiSound::Defeat));
    }

    #[test]
    fn results_pick_the_best_jingle() {
        assert_eq!(UiSound::for_result(Some(ResultMedal::Author), true), UiSound::MedalNadeo);
        assert_eq!(UiSound::for_result(Some(ResultMedal::Silver), false), UiSound::MedalSilver);
        assert_eq!(UiSound::for_result(None, true), UiSound::NewRecord);
        assert_eq!(UiSound::for_result(None, false), UiSound::Finish);
    }

    #[test]
    #[ignore]
    fn interface_sounds_in_the_packs() {
        let set = PackSet::open(tmf_paths::find_packs(None).expect("Packs folder")).expect("packs");
        for (f, p) in FILES.iter().zip(load(&set)) {
            let p = p.unwrap_or_else(|| panic!("{f}"));
            assert!(p.duration_s() > 0.02 && p.duration_s() < 20.0, "{f}: {} s", p.duration_s());
        }
    }
}
