//! Sound for the Rust client: engine, surfaces, collisions and race events with the game's
//! own sound files.
//!
//! Threading: `AudioControl` is owned by whoever drives the sound (sim or UI thread). It writes
//! plain atomics and pushes events into a lock-free ring; the audio callback reads them and
//! never takes a lock or allocates. cpal's stream lives on its own thread (it is not `Send`).

pub mod bank;
pub mod desc;
pub mod kart;
pub mod media;
pub mod mixer;
pub mod model;
pub mod music;
pub mod pcm;
pub mod skin;
pub mod sync;
pub mod tracker;
pub mod ui;
pub mod weather;

use std::ops::{Deref, DerefMut};
use std::sync::atomic::Ordering;
use std::sync::mpsc;
use std::sync::Arc;
use std::thread::JoinHandle;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SizedSample};
use tmf_pak::PackSet;
use tmf_scene::SimSnapshot;

pub use bank::SoundBank;
pub use tmf_media::Frame as MediaFrame;
pub use tracker::{Controls, Event};
pub use music::{MusicSource, MusicTrack};
pub use ui::{ResultMedal, UiSound, UiSounds};

pub use mixer::MAX_VEHICLES;
use mixer::{Mixer, Music, Shared};
use sync::{Mailbox, Producer, spsc};
use tracker::Tracker;

const EVENT_QUEUE: usize = 64;
const BUFFER_FRAMES: u32 = 256;

/// The checkpoint sound has three variants (`RaceCheckPoint`, `RaceCheckPointAhead`, `RaceCheckPointLate`
/// in the interface's `CPlugSoundMulti`): plain without a reference time, "ahead" when the time at the
/// checkpoint beats the reference (ghost or personal best), "late" when it does not. Environments with
/// their own checkpoint sound (Speed, Alpine, Rally) have no variants and always play that one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Standing {
    #[default]
    Neutral = 0,
    Ahead = 1,
    Late = 2,
}

impl Standing {
    /// From the time difference to the reference in ms (negative = faster); `None` = no reference.
    pub fn from_delta_ms(delta: Option<i64>) -> Standing {
        match delta {
            None => Standing::Neutral,
            Some(d) if d <= 0 => Standing::Ahead,
            Some(_) => Standing::Late,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Volumes {
    pub master: f32,
    pub engine: f32,
    pub effects: f32,
    pub music: f32,
}

/// Game-thread side: parameters, events and volumes.
pub struct AudioControl {
    shared: Arc<Shared>,
    events: Producer<Event>,
    music: Arc<Mailbox<Music>>,
    /// One per car (`MAX_VEHICLES`); only car 0's events reach the mixer.
    trackers: Vec<Tracker>,
    scratch: Vec<Event>,
    auto_events: bool,
    media: media::MediaPlayer,
}

impl AudioControl {
    fn new(shared: Arc<Shared>, events: Producer<Event>, music: Arc<Mailbox<Music>>) -> Self {
        Self {
            shared,
            events,
            music,
            trackers: (0..MAX_VEHICLES).map(|_| Tracker::new()).collect(),
            scratch: Vec::with_capacity(8),
            auto_events: true,
            media: media::MediaPlayer::default(),
        }
    }

    /// Call once per sim tick or frame. Checkpoint, finish, respawn, impact, landing and gear
    /// events are derived from the snapshot sequence unless `set_auto_events(false)`.
    pub fn update(&mut self, snapshot: &SimSnapshot) {
        self.update_with_controls(snapshot, None);
    }

    /// Like `update`, with the real pedal state when the caller knows it (live driving).
    pub fn update_with_controls(&mut self, snapshot: &SimSnapshot, controls: Option<Controls>) {
        self.update_car(0, snapshot, controls);
    }

    /// Cars whose loops sound (1 ..= `MAX_VEHICLES`): car 0 is the player's, the others are split-screen players.
    /// Cars 1.. play their engine, wind, brake and tyre loops only; every event sound belongs to car 0.
    pub fn set_cars(&mut self, n: usize) {
        let n = n.clamp(1, MAX_VEHICLES);
        if n != self.shared.vehicles.load(Ordering::Relaxed) as usize {
            for t in &mut self.trackers[n..] {
                t.reset();
            }
            self.shared.vehicles.store(n as u32, Ordering::Relaxed);
        }
    }

    /// Loudness and stereo position (-1 left .. 1 right) of car `k`'s loops; car 0 starts at 1 and centred.
    pub fn set_car_mix(&mut self, k: usize, gain: f32, pan: f32) {
        if let Some(c) = self.shared.car.get(k) {
            c.gain.set(gain.max(0.0));
            c.pan.set(pan.clamp(-1.0, 1.0));
        }
    }

    /// [`AudioControl::update_with_controls`] for car `k`.
    pub fn update_car(&mut self, k: usize, snapshot: &SimSnapshot, controls: Option<Controls>) {
        let (Some(s), Some(tracker)) = (self.shared.car.get(k), self.trackers.get_mut(k)) else { return };
        self.scratch.clear();
        let i = tracker.step(snapshot, controls, &mut self.scratch);
        s.rpm.set(i.rpm);
        s.load.set(i.load);
        s.speed_ms.set(i.speed_ms);
        s.lateral_ms.set(i.lateral_ms);
        s.contact.set(i.contact);
        s.brake.set(i.brake);
        if self.auto_events && k == 0 {
            for k in 0..self.scratch.len() {
                let e = self.scratch[k];
                self.events.push(e);
            }
        }
    }

    pub fn set_auto_events(&mut self, on: bool) {
        self.auto_events = on;
    }

    /// `EPlugSurfaceMaterialId` of the ground under the car (the snapshot does not carry it).
    pub fn set_surface(&mut self, id: u8) {
        self.set_car_surface(0, id);
    }

    pub fn set_car_surface(&mut self, k: usize, id: u8) {
        if let Some(c) = self.shared.car.get(k) {
            c.surface.store(u32::from(id), Ordering::Relaxed);
        }
    }

    /// Per wheel (FL, FR, RR, RL, the order of `tmf_scene::WHEEL_NAMES`): the ground material and the
    /// slipping flag of the physics (`Simulation::wheel_ground`) and the contact flags of the snapshot.
    /// With it the skid loops follow the game's own per-wheel slip decision instead of the sideways-speed
    /// estimate; call it once per frame before `update`.
    pub fn set_wheels(&mut self, ground: &[(u16, bool); 4], contact: &[bool; 4]) {
        self.set_car_wheels(0, ground, contact);
    }

    pub fn set_car_wheels(&mut self, k: usize, ground: &[(u16, bool); 4], contact: &[bool; 4]) {
        let Some(s) = self.shared.car.get(k) else { return };
        let mut bits = 0u32;
        for i in 0..4 {
            let touching = contact[i] && ground[i].0 != u16::MAX;
            bits |= u32::from(ground[i].1 && touching) << i | u32::from(touching) << (4 + i);
            s.wheel_surface[i].store(u32::from(ground[i].0.min(255)), Ordering::Relaxed);
        }
        s.wheel_bits.store(bits, Ordering::Relaxed);
        s.wheels_known.store(true, Ordering::Relaxed);
    }

    /// Back to the sideways-speed estimate (no physics wheel data).
    pub fn clear_wheels(&mut self) {
        self.clear_car_wheels(0);
    }

    pub fn clear_car_wheels(&mut self, k: usize) {
        if let Some(c) = self.shared.car.get(k) {
            c.wheels_known.store(false, Ordering::Relaxed);
            c.slip_known.store(false, Ordering::Relaxed);
        }
    }

    /// Per wheel slip of the physics (`Simulation::wheel_slip`, same order as `set_wheels`). With it a
    /// wheel's skid fades in with the slip ratio past the grip limit and its loudness follows the sideways
    /// speed of the contact patch, instead of switching with the flag. Call together with `set_wheels`.
    pub fn set_wheel_slip(&mut self, slip: &[tmf_scene::WheelSlip; 4]) {
        self.set_car_wheel_slip(0, Some(slip));
    }

    /// [`AudioControl::set_wheel_slip`] for car `k`; `None` clears it as [`AudioControl::clear_wheel_slip`] does.
    pub fn set_car_wheel_slip(&mut self, k: usize, slip: Option<&[tmf_scene::WheelSlip; 4]>) {
        let Some(s) = self.shared.car.get(k) else { return };
        match slip {
            Some(slip) => {
                for (i, w) in slip.iter().enumerate() {
                    s.wheel_ratio[i].set(w.ratio);
                    s.wheel_speed[i].set(w.speed);
                }
                s.slip_known.store(true, Ordering::Relaxed);
            }
            None => s.slip_known.store(false, Ordering::Relaxed),
        }
    }

    /// Reader for the files of MediaTracker sound blocks (path as stored in the clip). Without one, media sounds are skipped.
    pub fn set_media_reader(&mut self, reader: impl FnMut(&str) -> Option<Vec<u8>> + Send + 'static) {
        self.media.set_reader(Box::new(reader));
    }

    /// Decodes the sound files of a clip ahead of time (call when the clip is loaded) so `media_frame` never reads a file.
    pub fn media_preload<'a>(&mut self, paths: impl IntoIterator<Item = &'a str>) {
        self.media.preload(paths);
    }

    /// Feeds one evaluated MediaTracker frame (`tmf_media::evaluate`), once per rendered frame while a clip runs:
    /// starts sound blocks that became active (at their position), follows volume and pan, restarts after a seek,
    /// stops blocks that ended, and applies the clip's music and sound volumes to the music and the game sounds.
    pub fn media_frame(&mut self, frame: &tmf_media::Frame<'_>) {
        self.media.frame(&self.shared.media, frame);
    }

    /// Clip over (or left): stops all media sounds and restores the volumes.
    pub fn media_stop(&mut self) {
        self.media.stop(&self.shared.media);
    }

    pub(crate) fn weather_shared(&self) -> &weather::WeatherShared {
        &self.shared.weather
    }

    /// Decodes the weather recordings on a worker thread and hands them to the mixer when ready.
    pub(crate) fn request_weather(&mut self) {
        let shared = self.shared.clone();
        std::thread::spawn(move || match weather::WeatherBank::shared() {
            Ok(b) => shared.weather.bank.post(b),
            Err(e) => eprintln!("Weather sound: {e}"),
        });
    }

    pub(crate) fn load_weather(&mut self) -> Result<(), String> {
        self.shared.weather.bank.post(weather::WeatherBank::shared()?);
        Ok(())
    }

    /// Without slip data a flagged wheel is fully audible again (`set_wheels` alone).
    pub fn clear_wheel_slip(&mut self) {
        self.set_car_wheel_slip(0, None);
    }

    /// Which checkpoint sound the next checkpoint plays, see [`Standing`]. Stays set until changed.
    pub fn set_checkpoint_standing(&mut self, standing: Standing) {
        self.shared.standing.store(standing as u32, Ordering::Relaxed);
    }

    pub fn checkpoint(&mut self) {
        self.events.push(Event::Checkpoint);
    }

    pub fn lap(&mut self) {
        self.events.push(Event::Lap);
    }

    pub fn finish(&mut self) {
        self.events.push(Event::Finish);
    }

    /// 3, 2, 1, then 0 for "go".
    pub fn countdown(&mut self, n: u8) {
        self.events.push(Event::Countdown(n));
    }

    pub fn respawn(&mut self) {
        self.events.push(Event::Respawn);
    }

    /// `strength` 0..1.
    pub fn impact(&mut self, strength: f32) {
        self.events.push(Event::Impact(strength.clamp(0.0, 1.0)));
    }

    pub fn turbo(&mut self) {
        self.events.push(Event::Turbo);
    }

    /// Plays the car horn once (the environment's `*CarHorn.wav`, or the sample given to `set_custom_horn`).
    /// Call on the key-down edge, not while the key is held: the sound is a one-shot of 0.26 to 1.75 s.
    pub fn horn(&mut self) {
        self.events.push(Event::Horn);
    }

    /// A sound of the kart items; it follows the volume of the effects.
    pub fn kart(&mut self, sound: kart::KartSound, gain: f32, pan: f32, pitch: f32) {
        kart::prepare();
        self.events.push(Event::Kart { sound, gain: gain.clamp(0.0, 1.0), pan: pan.clamp(-1.0, 1.0), pitch: pitch.clamp(0.5, 3.0) });
    }

    /// A skin's own horn (`horn.wav` inside the skin, WAV or OGG bytes) replaces the environment's from the next `horn`.
    pub fn set_custom_horn(&mut self, bytes: &[u8]) -> Result<(), String> {
        let pcm = pcm::decode_any("horn.wav", bytes)?;
        self.shared.horn.post(Arc::new(pcm));
        Ok(())
    }

    pub fn volumes(&self) -> Volumes {
        let s = &self.shared;
        Volumes {
            master: s.master.get(),
            engine: s.engine.get(),
            effects: s.effects.get(),
            music: s.music.get(),
        }
    }

    pub fn set_volumes(&self, v: Volumes) {
        let s = &self.shared;
        s.master.set(v.master.clamp(0.0, 1.0));
        s.engine.set(v.engine.clamp(0.0, 1.0));
        s.effects.set(v.effects.clamp(0.0, 1.0));
        s.music.set(v.music.clamp(0.0, 1.0));
    }

    /// Decodes an OGG on a worker thread and loops it on the music channel when ready.
    pub fn play_music(&self, ogg: Vec<u8>) {
        let mailbox = self.music.clone();
        self.shared.stop_music.store(false, Ordering::Relaxed);
        std::thread::spawn(move || {
            if let Ok(p) = pcm::decode_ogg(&ogg) {
                let frames = p
                    .frames
                    .iter()
                    .map(|f| [(f[0] * 32767.0) as i16, (f[1] * 32767.0) as i16])
                    .collect();
                mailbox.post(Arc::new(Music { rate: p.rate, frames }));
            }
        });
    }

    pub fn stop_music(&self) {
        self.shared.stop_music.store(true, Ordering::Relaxed);
    }
}

type Setup = (Arc<SoundBank>, AudioControl, sync::Consumer<Event>, Arc<Shared>, Arc<Mailbox<Music>>);

fn setup(bank: SoundBank) -> Setup {
    let shared = Arc::new(Shared::default());
    let music = Arc::new(Mailbox::default());
    let (tx, rx) = spsc(EVENT_QUEUE);
    let control = AudioControl::new(shared.clone(), tx, music.clone());
    (Arc::new(bank), control, rx, shared, music)
}

pub struct AudioEngine {
    control: AudioControl,
    bank: Arc<SoundBank>,
    stop: Option<mpsc::Sender<bool>>,
    thread: Option<JoinHandle<()>>,
    pub device: String,
    pub sample_rate: u32,
}

impl Deref for AudioEngine {
    type Target = AudioControl;
    fn deref(&self) -> &AudioControl {
        &self.control
    }
}

impl DerefMut for AudioEngine {
    fn deref_mut(&mut self) -> &mut AudioControl {
        &mut self.control
    }
}

impl AudioEngine {
    /// Loads the environment's sounds and starts playback on the default output device.
    pub fn new(set: &PackSet, environment: &str) -> Result<Self, String> {
        Self::new_on(set, environment, None)
    }

    /// Like [`AudioEngine::new`] on the output device named `device` (from [`output_devices`]);
    /// `None` or a name that no longer exists means the default device.
    pub fn new_on(set: &PackSet, environment: &str, device: Option<&str>) -> Result<Self, String> {
        let bank = SoundBank::load(set, environment)?;
        Self::from_bank_on(bank, device)
    }

    /// Starts playback from a preloaded [`SoundBank`] (for example after applying a skin's engine
    /// sounds with [`SoundBank::apply_skin_engine`]) on the default output device.
    pub fn from_bank(bank: SoundBank) -> Result<Self, String> {
        Self::from_bank_on(bank, None)
    }

    /// Like [`AudioEngine::from_bank`] on the output device named `device`.
    pub fn from_bank_on(bank: SoundBank, device: Option<&str>) -> Result<Self, String> {
        let device = device.map(str::to_string);
        let (bank, control, rx, shared, music) = setup(bank);
        let (init_tx, init_rx) = mpsc::channel::<Result<(String, u32), String>>();
        let (stop_tx, stop_rx) = mpsc::channel::<bool>();
        let thread_bank = bank.clone();
        let thread = std::thread::Builder::new()
            .name("tmf-audio".into())
            .spawn(move || match start_stream(device.as_deref(), thread_bank, shared, rx, music) {
                Ok((stream, device, rate)) => {
                    let _ = init_tx.send(Ok((device, rate)));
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
        let (device, sample_rate) = init_rx
            .recv()
            .map_err(|_| "audio thread ended early".to_string())??;
        Ok(Self {
            control,
            bank,
            stop: Some(stop_tx),
            thread: Some(thread),
            device,
            sample_rate,
        })
    }

    pub fn bank(&self) -> &SoundBank {
        &self.bank
    }

    /// Stops or restarts the output stream (app in the background) without losing the engine's state.
    pub fn set_paused(&self, paused: bool) {
        if let Some(s) = &self.stop {
            let _ = s.send(paused);
        }
    }
}

impl Drop for AudioEngine {
    fn drop(&mut self) {
        drop(self.stop.take());
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// Names of the output devices, default device first. Empty without a sound system.
pub fn output_devices() -> Vec<String> {
    let host = cpal::default_host();
    let default = host.default_output_device().and_then(|d| d.name().ok());
    let names: Vec<String> = host
        .output_devices()
        .map(|it| it.filter_map(|d| d.name().ok()).collect())
        .unwrap_or_default();
    order_devices(names, default)
}

/// Unique names in the order given, the default device first (it is listed even when the host did not enumerate it).
fn order_devices(names: Vec<String>, default: Option<String>) -> Vec<String> {
    let mut out: Vec<String> = default.into_iter().collect();
    for n in names {
        if !out.contains(&n) {
            out.push(n);
        }
    }
    out
}

/// The device named `name`, else the default one (a saved device may have been unplugged).
pub(crate) fn output_device(name: Option<&str>) -> Result<cpal::Device, String> {
    let host = cpal::default_host();
    if let Some(name) = name
        && let Ok(mut it) = host.output_devices()
        && let Some(d) = it.find(|d| d.name().is_ok_and(|n| n == name))
    {
        return Ok(d);
    }
    let default = host.default_output_device();
    // ALSA without a `default` PCM (no pipewire-alsa / pulse default config, e.g. WSLg) still lists the sound
    // server's own PCMs; opening `default` would fail with "device no longer available".
    #[cfg(target_os = "linux")]
    if default.as_ref().is_none_or(|d| d.default_output_config().is_err())
        && let Ok(devices) = host.output_devices()
    {
        let devices: Vec<cpal::Device> = devices.collect();
        for server in ["pipewire", "pulse"] {
            if let Some(d) = devices.iter().find(|d| d.name().is_ok_and(|n| n == server))
                && d.default_output_config().is_ok()
            {
                return Ok(d.clone());
            }
        }
    }
    default.ok_or_else(|| "no audio output device".to_string())
}

fn start_stream(
    device: Option<&str>,
    bank: Arc<SoundBank>,
    shared: Arc<Shared>,
    rx: sync::Consumer<Event>,
    music: Arc<Mailbox<Music>>,
) -> Result<(cpal::Stream, String, u32), String> {
    let device = output_device(device)?;
    let name = device.name().unwrap_or_else(|_| "unknown".into());
    let supported = device.default_output_config().map_err(|e| e.to_string())?;
    let format = supported.sample_format();
    let mut config = supported.config();
    if let cpal::SupportedBufferSize::Range { min, max } = supported.buffer_size() {
        config.buffer_size = cpal::BufferSize::Fixed(BUFFER_FRAMES.clamp(*min, *max));
    }
    let rate = config.sample_rate.0;
    let channels = usize::from(config.channels);
    let mut mixer = Mixer::new(bank, rate, shared, rx, music);
    let stream = build_stream(&device, &config, format, move |out: &mut [f32]| mixer.render(out, channels))?;
    stream.play().map_err(|e| e.to_string())?;
    Ok((stream, name, rate))
}

/// Output stream that fills interleaved f32 frames through `render`, converted to the device format.
pub(crate) fn build_stream(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    format: cpal::SampleFormat,
    render: impl FnMut(&mut [f32]) + Send + 'static,
) -> Result<cpal::Stream, String> {
    match format {
        cpal::SampleFormat::F32 => build::<f32>(device, config, render),
        cpal::SampleFormat::I16 => build::<i16>(device, config, render),
        cpal::SampleFormat::U16 => build::<u16>(device, config, render),
        other => Err(format!("sample format {other:?} not supported")),
    }
}

fn build<T>(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    mut render: impl FnMut(&mut [f32]) + Send + 'static,
) -> Result<cpal::Stream, String>
where
    T: SizedSample + FromSample<f32>,
{
    let mut scratch: Vec<f32> = Vec::with_capacity(16384);
    device
        .build_output_stream(
            config,
            move |data: &mut [T], _| {
                scratch.resize(data.len(), 0.0);
                render(&mut scratch);
                for (d, s) in data.iter_mut().zip(&scratch) {
                    *d = T::from_sample(*s);
                }
            },
            |e| eprintln!("audio stream error: {e}"),
            None,
        )
        .map_err(|e| e.to_string())
}

/// Same mixer without a device: renders into memory (tests, WAV export).
pub struct OfflineEngine {
    control: AudioControl,
    mixer: Mixer,
    bank: Arc<SoundBank>,
}

impl Deref for OfflineEngine {
    type Target = AudioControl;
    fn deref(&self) -> &AudioControl {
        &self.control
    }
}

impl DerefMut for OfflineEngine {
    fn deref_mut(&mut self) -> &mut AudioControl {
        &mut self.control
    }
}

impl OfflineEngine {
    pub fn new(set: &PackSet, environment: &str, sample_rate: u32) -> Result<Self, String> {
        Ok(Self::from_bank(SoundBank::load(set, environment)?, sample_rate))
    }

    pub fn from_bank(bank: SoundBank, sample_rate: u32) -> Self {
        let (bank, control, rx, shared, music) = setup(bank);
        let mixer = Mixer::new(bank.clone(), sample_rate, shared, rx, music);
        Self {
            control,
            mixer,
            bank,
        }
    }

    pub fn bank(&self) -> &SoundBank {
        &self.bank
    }

    pub fn sample_rate(&self) -> u32 {
        self.mixer.sample_rate()
    }

    /// Weather sound in an export, before the first `render` (see [`weather::Director::begin_export`]).
    pub fn begin_weather(&mut self, director: &mut weather::Director, values: &tmf_shaderpack::TmvsValues) -> Result<(), String> {
        director.begin_export(&mut self.control, values)?;
        self.mixer.start_weather_at_volume();
        Ok(())
    }

    /// Appends `frames` interleaved stereo frames to `out`.
    pub fn render(&mut self, frames: usize, out: &mut Vec<f32>) {
        let start = out.len();
        out.resize(start + frames * 2, 0.0);
        self.mixer.render(&mut out[start..], 2);
    }

    /// Mixes `duration_s` seconds starting at timeline position `start_s` as fast as the CPU
    /// allows (video export). The timeline is cut into steps of `step_s` (use the 10 ms physics
    /// tick); before each step `feed(t, control)` sets the parameters and events valid at time `t`,
    /// e.g. `control.update(&snapshot_at(t))`. Step lengths in frames come from cumulative
    /// rounding, so the result has exactly `round(duration_s * rate)` stereo frames and an event
    /// fed at step k starts at frame `round(k * step_s * rate)`, independent of the step size.
    /// The mixing code is the live callback's; only the chunking differs (parameters ramp over a
    /// step instead of over a device buffer).
    pub fn render_timeline(
        &mut self,
        start_s: f64,
        duration_s: f64,
        step_s: f64,
        mut feed: impl FnMut(f64, &mut AudioControl),
    ) -> Vec<f32> {
        let rate = f64::from(self.sample_rate());
        let total = (duration_s.max(0.0) * rate).round() as u64;
        let step_s = step_s.max(1.0 / rate);
        let mut out = Vec::with_capacity(total as usize * 2);
        let mut done = 0u64;
        let mut k = 0u64;
        while done < total {
            feed(start_s + k as f64 * step_s, &mut self.control);
            k += 1;
            let target = (((k as f64) * step_s * rate).round() as u64).min(total);
            let n = target.saturating_sub(done);
            if n > 0 {
                self.render(n as usize, &mut out);
                done = target;
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bank::SurfaceLoops;
    use crate::pcm::Pcm;

    fn engine() -> OfflineEngine {
        let beep: Vec<[f32; 2]> = (0..4800)
            .map(|i| {
                let v = (i as f32 / 48000.0 * 1000.0 * std::f32::consts::TAU).sin() * 0.5;
                [v, v]
            })
            .collect();
        let bank = SoundBank {
            checkpoint: Some(Arc::new(Pcm { rate: 48000, frames: beep })),
            surfaces: vec![SurfaceLoops::default(); 31],
            impact: vec![[None, None]; 31],
            ..Default::default()
        };
        OfflineEngine::from_bank(bank, 48000)
    }

    #[test]
    fn device_list_has_the_default_first_and_no_duplicates() {
        let names = vec!["Lautsprecher".to_string(), "Kopfhoerer".into(), "Lautsprecher".into(), "HDMI".into()];
        assert_eq!(order_devices(names.clone(), Some("HDMI".into())), ["HDMI", "Lautsprecher", "Kopfhoerer"]);
        assert_eq!(order_devices(names, None), ["Lautsprecher", "Kopfhoerer", "HDMI"]);
        assert_eq!(order_devices(vec![], Some("X".into())), ["X"]);
        assert!(order_devices(vec![], None).is_empty());
    }

    /// Only enumerates; opens no stream and makes no sound.
    #[test]
    #[ignore]
    fn lists_the_output_devices_of_this_machine() {
        let d = output_devices();
        println!("{d:?}");
        assert!(!d.is_empty());
    }

    #[test]
    fn timeline_has_exact_length_and_places_events_on_their_step() {
        let mut e = engine();
        e.set_volumes(Volumes { master: 1.0, engine: 0.0, effects: 1.0, music: 0.0 });
        let mut fired = false;
        let out = e.render_timeline(10.0, 2.0, 0.01, |t, c| {
            if !fired && t >= 10.5 - 1e-9 {
                fired = true;
                c.checkpoint();
            }
        });
        assert_eq!(out.len(), 2 * 96000);
        let first = out.chunks(2).position(|f| f[0].abs() > 0.01).unwrap();
        assert!((first as i64 - 24000).abs() <= 2, "{first}");
        assert!(out[..2 * 23990].iter().all(|&s| s == 0.0));
    }

    #[test]
    fn step_size_does_not_move_events_or_change_the_length() {
        let run = |step: f64| {
            let mut e = engine();
            e.set_volumes(Volumes { master: 1.0, engine: 0.0, effects: 1.0, music: 0.0 });
            let mut fired = false;
            let out = e.render_timeline(0.0, 1.0, step, |t, c| {
                if !fired && t >= 0.25 - 1e-9 {
                    fired = true;
                    c.checkpoint();
                }
            });
            (out.len(), out.chunks(2).position(|f| f[0].abs() > 0.01).unwrap())
        };
        let (la, fa) = run(0.01);
        let (lb, fb) = run(1.0 / 60.0);
        assert_eq!(la, lb);
        assert!((fa as i64 - 12000).abs() <= 2 && (fb as i64 - 12000).abs() <= 800, "{fa} {fb}");
    }

    #[test]
    fn only_the_first_car_plays_event_sounds() {
        let run = |car: usize| {
            let mut e = engine();
            e.set_volumes(Volumes { master: 1.0, engine: 0.0, effects: 1.0, music: 0.0 });
            e.set_cars(2);
            let mut s = SimSnapshot::default();
            e.update_car(car, &s, None);
            s.tick = 1;
            s.checkpoints_collected = 1;
            e.update_car(car, &s, None);
            let mut out = Vec::new();
            e.render(4800, &mut out);
            out.iter().any(|v| v.abs() > 0.01)
        };
        assert!(run(0));
        assert!(!run(1));
    }

    #[test]
    fn is_much_faster_than_real_time() {
        let mut e = engine();
        let t = std::time::Instant::now();
        let out = e.render_timeline(0.0, 60.0, 0.01, |_, c| c.set_volumes(Volumes { master: 1.0, engine: 1.0, effects: 1.0, music: 0.0 }));
        assert_eq!(out.len(), 2 * 48000 * 60);
        assert!(t.elapsed().as_secs_f64() < 10.0, "{:?}", t.elapsed());
    }
}
