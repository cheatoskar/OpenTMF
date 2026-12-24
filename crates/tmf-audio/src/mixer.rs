//! The DSP core. `Mixer::render` is what the audio callback runs; it does not lock, block or
//! allocate after construction. The same code renders offline for tests and WAV output.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use crate::bank::{Layer, SoundBank};
use crate::media::{MediaShared, MediaVoices};
use crate::model::{
    WheelSkid, engine_component, lerp_clamped, skid_component, skid_slot, smoothstep, surface_slot, texture_component, trapezoid,
};
use crate::pcm::Pcm;
use crate::sync::{AtomicF32, Consumer, Mailbox};
use crate::tracker::Event;
use crate::weather::{WeatherShared, WeatherVoices};

const BLOCK: usize = 1024;
const MAX_SHOTS: usize = 24;
pub const ENGINE_TRIM: f32 = 0.5;
const FX_TRIM: f32 = 0.8;
/// The one-shots carry the original's volumes (`CPlugSound`); this puts them on the engine's scale.
const SHOT_SCALE: f32 = ENGINE_TRIM / FX_TRIM;
const MUSIC_TRIM: f32 = 0.6;
const SLIP_PER_MS: f32 = 0.5;
/// Wheels below this speed (m/s) do not squeal even when the physics flags them as slipping.
const SKID_MIN_SPEED_MS: f32 = 1.0;
const SLOTS: usize = crate::desc::SURFACE_SLOTS;
const RPM_SMOOTHING_S: f32 = 0.03;

/// Cars whose engine, wind, brake and tyre loops sound at once (split screen: one per player).
pub const MAX_VEHICLES: usize = 4;

/// Values the game threads write and the audio thread reads.
#[derive(Debug)]
pub struct Shared {
    /// Car 0 is the player's (and the one the event sounds belong to); cars 1.. sound while `vehicles` counts them.
    pub car: [VehicleShared; MAX_VEHICLES],
    pub vehicles: AtomicU32,
    pub media: MediaShared,
    pub weather: WeatherShared,
    /// A skin's own horn sample (`horn.wav`), picked up with the next `Event::Horn`.
    pub horn: Mailbox<Pcm>,
    /// 0 = no reference, 1 = ahead of it, 2 = behind it (checkpoint variant).
    pub standing: AtomicU32,
    pub master: AtomicF32,
    pub engine: AtomicF32,
    pub effects: AtomicF32,
    pub music: AtomicF32,
    pub stop_music: AtomicBool,
}

impl Default for Shared {
    fn default() -> Self {
        Self {
            car: std::array::from_fn(|_| VehicleShared::default()),
            vehicles: AtomicU32::new(1),
            media: MediaShared::default(),
            weather: WeatherShared::default(),
            horn: Mailbox::default(),
            standing: AtomicU32::new(0),
            master: AtomicF32::new(1.0),
            engine: AtomicF32::new(1.0),
            effects: AtomicF32::new(1.0),
            music: AtomicF32::new(0.5),
            stop_music: AtomicBool::new(false),
        }
    }
}

/// State of one car for its loops.
#[derive(Debug)]
pub struct VehicleShared {
    pub rpm: AtomicF32,
    pub load: AtomicF32,
    pub speed_ms: AtomicF32,
    pub lateral_ms: AtomicF32,
    pub contact: AtomicF32,
    pub brake: AtomicF32,
    pub surface: AtomicU32,
    /// Per wheel (FL, FR, RR, RL) from the physics: bit `i` = the wheel slips, bit `4 + i` = it touches
    /// the ground. Only valid while `wheels_known`.
    pub wheel_bits: AtomicU32,
    pub wheel_surface: [AtomicU32; 4],
    pub wheels_known: AtomicBool,
    /// Per wheel slip ratio and sideways speed of the contact patch (m/s); valid while `slip_known`.
    pub wheel_ratio: [AtomicF32; 4],
    pub wheel_speed: [AtomicF32; 4],
    pub slip_known: AtomicBool,
    /// Loudness of this car's loops and its place between the speakers (-1 left .. 1 right).
    pub gain: AtomicF32,
    pub pan: AtomicF32,
}

impl Default for VehicleShared {
    fn default() -> Self {
        Self {
            rpm: AtomicF32::new(0.0),
            load: AtomicF32::new(0.0),
            speed_ms: AtomicF32::new(0.0),
            lateral_ms: AtomicF32::new(0.0),
            contact: AtomicF32::new(1.0),
            brake: AtomicF32::new(0.0),
            surface: AtomicU32::new(16),
            wheel_bits: AtomicU32::new(0),
            wheel_surface: std::array::from_fn(|_| AtomicU32::new(16)),
            wheels_known: AtomicBool::new(false),
            wheel_ratio: std::array::from_fn(|_| AtomicF32::new(0.0)),
            wheel_speed: std::array::from_fn(|_| AtomicF32::new(0.0)),
            slip_known: AtomicBool::new(false),
            gain: AtomicF32::new(1.0),
            pan: AtomicF32::new(0.0),
        }
    }
}

/// Decoded music, 16 bit to keep multi-minute tracks small.
pub struct Music {
    pub rate: u32,
    pub frames: Vec<[i16; 2]>,
}

struct LoopVoice {
    pcm: Arc<Pcm>,
    pos: f64,
    gain: f32,
    ratio: f32,
}

impl LoopVoice {
    fn new(pcm: Arc<Pcm>) -> Self {
        Self {
            pcm,
            pos: 0.0,
            gain: 0.0,
            ratio: 1.0,
        }
    }

    /// Adds the loop into `bus`, ramping gain and rate linearly to the targets.
    fn mix(&mut self, bus: &mut [[f32; 2]], gain: f32, pitch: f32, out_rate: u32) {
        let n = bus.len();
        if self.gain < 1e-4 && gain < 1e-4 {
            self.gain = 0.0;
            return;
        }
        let len = self.pcm.frames.len();
        if len < 2 {
            return;
        }
        let rate = self.pcm.rate as f32 / out_rate as f32;
        let (g0, r0) = (self.gain, self.ratio);
        for (i, out) in bus.iter_mut().enumerate() {
            let t = (i + 1) as f32 / n as f32;
            let g = g0 + (gain - g0) * t;
            let step = (r0 + (pitch - r0) * t) * rate;
            let idx = self.pos as usize;
            let frac = (self.pos - idx as f64) as f32;
            let a = self.pcm.frames[idx];
            let b = self.pcm.frames[(idx + 1) % len];
            out[0] += (a[0] + (b[0] - a[0]) * frac) * g;
            out[1] += (a[1] + (b[1] - a[1]) * frac) * g;
            self.pos += f64::from(step);
            if self.pos >= len as f64 {
                self.pos -= len as f64;
            }
        }
        self.gain = gain;
        self.ratio = pitch;
    }
}

/// The loops of one car: engine layers, vibration, wind, brakes, rolling and skids.
struct CarVoices {
    engine: Vec<LoopVoice>,
    vibration: Option<LoopVoice>,
    wind: Option<LoopVoice>,
    brakes: Option<LoopVoice>,
    texture: Vec<Option<LoopVoice>>,
    skid: Vec<Option<LoopVoice>>,
    skid_front: Vec<Option<LoopVoice>>,
    wheel_skid: [WheelSkid; 4],
    rpm: f32,
}

impl CarVoices {
    fn new(bank: &SoundBank) -> Self {
        let voice = |l: &Layer| LoopVoice::new(l.pcm.clone());
        Self {
            engine: bank.engine.iter().map(voice).collect(),
            vibration: bank.vibration.clone().map(LoopVoice::new),
            wind: bank.wind.clone().map(LoopVoice::new),
            brakes: bank.brakes.clone().map(LoopVoice::new),
            texture: bank.surfaces.iter().map(|s| s.texture.as_ref().map(voice)).collect(),
            skid: bank.surfaces.iter().map(|s| s.skid.as_ref().map(voice)).collect(),
            skid_front: bank
                .skid_front
                .iter()
                .map(|s| {
                    s.as_ref().map(|l| {
                        let mut v = voice(l);
                        v.pos = l.pcm.frames.len() as f64 / 2.0;
                        v
                    })
                })
                .collect(),
            wheel_skid: [WheelSkid::default(); 4],
            rpm: 0.0,
        }
    }

    /// Silent start for a car that joins (no allocation: runs on the audio thread).
    fn reset(&mut self) {
        let loops = self.engine.iter_mut().chain(self.texture.iter_mut().flatten()).chain(self.skid.iter_mut().flatten());
        for v in loops.chain(self.skid_front.iter_mut().flatten()).chain([&mut self.vibration, &mut self.wind, &mut self.brakes].into_iter().flatten()) {
            v.gain = 0.0;
        }
        self.wheel_skid = [WheelSkid::default(); 4];
        self.rpm = 0.0;
    }

    /// Adds this car's loops into the engine and effect buses (`eng`, `fx`, both `n` frames long).
    fn render(&mut self, bank: &SoundBank, sh: &VehicleShared, eng: &mut [[f32; 2]], fx: &mut [[f32; 2]], dt: f32, rate: u32) {
        let rpm_target = sh.rpm.get();
        self.rpm += (rpm_target - self.rpm) * (1.0 - (-dt / RPM_SMOOTHING_S).exp());
        let (rpm, load) = (self.rpm, sh.load.get().clamp(0.0, 1.0));
        let speed_ms = sh.speed_ms.get();
        let speed_kmh = speed_ms * 3.6;
        let contact = sh.contact.get().clamp(0.0, 1.0);
        let slip = sh.lateral_ms.get() * SLIP_PER_MS;
        let brake = sh.brake.get();
        let surface = sh.surface.load(Ordering::Relaxed) as u8;

        let wheels_known = sh.wheels_known.load(Ordering::Relaxed);
        let (front_n, rear_n) = self.slipping_wheels(bank, sh, dt, wheels_known && speed_ms > SKID_MIN_SPEED_MS);
        let lv = &bank.levels;
        for (voice, layer) in self.engine.iter_mut().zip(&bank.engine) {
            let (g, p) = engine_component(&layer.comp, rpm, load);
            voice.mix(eng, g * lv.engine, p, rate);
        }
        if let Some(v) = &mut self.vibration {
            // The description's fade and pitch ranges (50..10000, 100..800) match km/h, not rpm.
            let (g, p) = match &bank.vibration_comp {
                Some(c) => engine_component(c, speed_kmh, load),
                None => (0.3 * load * smoothstep(40.0, 250.0, speed_kmh), 0.7 + speed_kmh / 400.0),
            };
            v.mix(eng, g * lv.vibration, p, rate);
        }

        if let Some(v) = &mut self.wind {
            let (g, p) = match &bank.wind_comp {
                Some(c) => (trapezoid(c.fade, speed_kmh) * c.volume, lerp_clamped(c.pitch, c.pitch_range, speed_kmh)),
                None => (0.6 * smoothstep(100.0, 400.0, speed_kmh), 0.8 + 0.4 * smoothstep(100.0, 400.0, speed_kmh)),
            };
            v.mix(fx, g * lv.wind * SHOT_SCALE, p, rate);
        }
        if let Some(v) = &mut self.brakes {
            let g = bank.volumes.brakes * brake * smoothstep(3.0, 15.0, speed_ms) * contact;
            v.mix(fx, g * SHOT_SCALE, 1.0, rate);
        }
        let active = surface_slot(surface, |s| self.texture.get(s).is_some_and(Option::is_some));
        for (s, layer) in bank.surfaces.iter().enumerate() {
            let on = s == active;
            if let (Some(v), Some(l)) = (&mut self.texture[s], &layer.texture) {
                let (g, p) = texture_component(&l.comp, speed_kmh, contact);
                v.mix(fx, if on { g * lv.wheels * SHOT_SCALE } else { 0.0 }, p, rate);
            }
            let rear_layer = layer.skid.as_ref();
            let front_layer = bank.skid_front.get(s).and_then(Option::as_ref);
            if wheels_known {
                // Wheels without a loop of their own group use the other group's.
                let (nf, nr) = match (front_layer.is_some(), rear_layer.is_some()) {
                    (true, true) => (front_n[s], rear_n[s]),
                    (true, false) => (front_n[s] + rear_n[s], 0.0),
                    _ => (0.0, front_n[s] + rear_n[s]),
                };
                let share = |n: f32| (n / 2.0).min(1.0);
                if let (Some(Some(v)), Some(l)) = (self.skid_front.get_mut(s), front_layer) {
                    v.mix(fx, l.comp.volume * lv.wheels_front * share(nf) * SHOT_SCALE, 1.0, rate);
                }
                if let (Some(v), Some(l)) = (&mut self.skid[s], rear_layer) {
                    v.mix(fx, l.comp.volume * lv.wheels * share(nr) * SHOT_SCALE, 1.0, rate);
                }
            } else if let (Some(v), Some(l)) = (&mut self.skid[s], rear_layer) {
                let g = skid_component(&l.comp, slip, contact) * lv.wheels * SHOT_SCALE;
                v.mix(fx, if on { g } else { 0.0 }, 1.0, rate);
            }
        }
    }

    /// Skid level (one per fully squealing wheel) per skid slot, front axle and rear axle. With slip data a
    /// wheel's level follows its envelope (`WheelSkid`); with only the flag it is 1 while the flag is set.
    /// `active` is false when the car is too slow; the envelopes then release.
    fn slipping_wheels(&mut self, bank: &SoundBank, sh: &VehicleShared, dt: f32, active: bool) -> ([f32; SLOTS], [f32; SLOTS]) {
        let bits = sh.wheel_bits.load(Ordering::Relaxed);
        let slip_known = sh.slip_known.load(Ordering::Relaxed);
        let has_skid = |s: usize| self.skid.get(s).is_some_and(Option::is_some) || self.skid_front.get(s).is_some_and(Option::is_some);
        let (mut front, mut rear) = ([0f32; SLOTS], [0f32; SLOTS]);
        for w in 0..4 {
            let touching = active && bits & (1 << (4 + w)) != 0;
            let id = sh.wheel_surface[w].load(Ordering::Relaxed) as u8;
            let slot = skid_slot(id, has_skid).min(SLOTS - 1);
            let level = if slip_known {
                let layer = if w < 2 {
                    bank.skid_front.get(slot).and_then(Option::as_ref).or(bank.surfaces[slot].skid.as_ref())
                } else {
                    bank.surfaces[slot].skid.as_ref().or(bank.skid_front.get(slot).and_then(Option::as_ref))
                };
                let fade = layer.map_or([0.3, 0.9, 2.0, 3.0], |l| l.comp.fade);
                self.wheel_skid[w].step(dt, touching, sh.wheel_ratio[w].get(), sh.wheel_speed[w].get(), fade)
            } else if touching && bits & (1 << w) != 0 {
                1.0
            } else {
                0.0
            };
            if w < 2 { front[slot] += level } else { rear[slot] += level }
        }
        (front, rear)
    }
}

/// Left and right gain of a car's loops: `pan` -1 is the left speaker only, 1 the right one, 0 both at `gain`.
pub fn pan_gains(gain: f32, pan: f32) -> (f32, f32) {
    let pan = pan.clamp(-1.0, 1.0);
    (gain * (1.0 - pan.max(0.0)), gain * (1.0 + pan.min(0.0)))
}

struct Shot {
    pcm: Arc<Pcm>,
    pos: f64,
    /// Left and right.
    gain: [f32; 2],
    speed: f64,
}

struct MusicVoice {
    track: Arc<Music>,
    pos: f64,
    fade: f32,
}

pub struct Mixer {
    bank: Arc<SoundBank>,
    out_rate: u32,
    shared: Arc<Shared>,
    events: Consumer<Event>,
    music_box: Arc<Mailbox<Music>>,
    cars: Vec<CarVoices>,
    /// Cars that sounded in the last block (a car joining again starts silent).
    cars_on: usize,
    custom_horn: Option<Arc<Pcm>>,
    shots: Vec<Shot>,
    music: Option<MusicVoice>,
    gear_cycle: usize,
    engine_bus: Vec<[f32; 2]>,
    fx_bus: Vec<[f32; 2]>,
    music_bus: Vec<[f32; 2]>,
    media_bus: Vec<[f32; 2]>,
    /// One car's loops before its gain and pan (all cars but a lone, centred car 0).
    car_engine_bus: Vec<[f32; 2]>,
    car_fx_bus: Vec<[f32; 2]>,
    media: MediaVoices,
    weather: WeatherVoices,
}

impl Mixer {
    pub fn new(
        bank: Arc<SoundBank>,
        out_rate: u32,
        shared: Arc<Shared>,
        events: Consumer<Event>,
        music_box: Arc<Mailbox<Music>>,
    ) -> Self {
        let seed = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(1, |d| d.subsec_nanos());
        Self {
            cars: (0..MAX_VEHICLES).map(|_| CarVoices::new(&bank)).collect(),
            cars_on: 1,
            custom_horn: None,
            shots: Vec::with_capacity(MAX_SHOTS),
            music: None,
            gear_cycle: 0,
            engine_bus: vec![[0.0; 2]; BLOCK],
            fx_bus: vec![[0.0; 2]; BLOCK],
            music_bus: vec![[0.0; 2]; BLOCK],
            media_bus: vec![[0.0; 2]; BLOCK],
            car_engine_bus: vec![[0.0; 2]; BLOCK],
            car_fx_bus: vec![[0.0; 2]; BLOCK],
            media: MediaVoices::default(),
            weather: WeatherVoices::new(seed),
            bank,
            out_rate,
            shared,
            events,
            music_box,
        }
    }

    pub fn sample_rate(&self) -> u32 {
        self.out_rate
    }

    pub(crate) fn start_weather_at_volume(&mut self) {
        self.weather.start_at_volume(&self.shared.weather);
    }

    /// Renders interleaved frames of `channels` channels (mono is mixed down, extra channels stay silent).
    pub fn render(&mut self, out: &mut [f32], channels: usize) {
        let channels = channels.max(1);
        self.drain_events();
        let mut offset = 0;
        let total = out.len() / channels;
        while offset < total {
            let n = (total - offset).min(BLOCK);
            self.render_block(&mut out[offset * channels..(offset + n) * channels], channels, n);
            offset += n;
        }
    }

    fn render_block(&mut self, out: &mut [f32], channels: usize, n: usize) {
        for b in [&mut self.engine_bus, &mut self.fx_bus, &mut self.music_bus, &mut self.media_bus] {
            b[..n].fill([0.0; 2]);
        }
        let dt = n as f32 / self.out_rate as f32;
        let sh = &*self.shared;
        // The clip's music effect scales the game's sounds and the music, not the clip's own sound blocks.
        let (clip_music, clip_sound) = (sh.media.music.get().max(0.0), sh.media.sound.get().max(0.0));
        let (master, ve, vf, vm, vmedia) = (
            sh.master.get(),
            sh.engine.get() * ENGINE_TRIM * clip_sound,
            sh.effects.get() * FX_TRIM * clip_sound,
            sh.music.get() * MUSIC_TRIM * clip_music,
            sh.effects.get() * ENGINE_TRIM,
        );

        let rate = self.out_rate;
        let count = (sh.vehicles.load(Ordering::Relaxed) as usize).clamp(1, MAX_VEHICLES);
        for k in 0..count {
            let car = &mut self.cars[k];
            if k >= self.cars_on {
                car.reset();
            }
            let vs = &sh.car[k];
            let (gl, gr) = pan_gains(vs.gain.get(), vs.pan.get());
            if k == 0 && gl == 1.0 && gr == 1.0 {
                // A lone centred car mixes straight into the buses, exactly as before there were several.
                car.render(&self.bank, vs, &mut self.engine_bus[..n], &mut self.fx_bus[..n], dt, rate);
                continue;
            }
            let (eng, fx) = (&mut self.car_engine_bus[..n], &mut self.car_fx_bus[..n]);
            eng.fill([0.0; 2]);
            fx.fill([0.0; 2]);
            car.render(&self.bank, vs, eng, fx, dt, rate);
            for (bus, own) in [(&mut self.engine_bus, &*eng), (&mut self.fx_bus, &*fx)] {
                for (o, c) in bus[..n].iter_mut().zip(own) {
                    o[0] += c[0] * gl;
                    o[1] += c[1] * gr;
                }
            }
        }
        self.cars_on = count;

        self.mix_shots(n);
        self.mix_music(n);
        self.media.mix(&self.shared.media, &mut self.media_bus[..n], rate);

        for i in 0..n {
            let mut l = self.engine_bus[i][0] * ve + self.fx_bus[i][0] * vf + self.music_bus[i][0] * vm + self.media_bus[i][0] * vmedia;
            let mut r = self.engine_bus[i][1] * ve + self.fx_bus[i][1] * vf + self.music_bus[i][1] * vm + self.media_bus[i][1] * vmedia;
            l = (l * master).tanh();
            r = (r * master).tanh();
            let frame = &mut out[i * channels..(i + 1) * channels];
            if channels == 1 {
                frame[0] = (l + r) * 0.5;
            } else {
                frame[0] = l;
                frame[1] = r;
                frame[2..].fill(0.0);
            }
        }
        // A sound of its own next to the game's, as TMVS plays it: not through the game's soft limit.
        self.weather.mix(&self.shared.weather, out, channels, rate, master);
    }

    fn mix_shots(&mut self, n: usize) {
        let rate_ratio = |p: &Pcm, out_rate: u32| p.rate as f64 / f64::from(out_rate);
        let fx = &mut self.fx_bus[..n];
        let out_rate = self.out_rate;
        self.shots.retain_mut(|s| {
            let step = rate_ratio(&s.pcm, out_rate) * s.speed;
            let len = s.pcm.frames.len();
            for out in fx.iter_mut() {
                let idx = s.pos as usize;
                if idx + 1 >= len {
                    return false;
                }
                let frac = (s.pos - idx as f64) as f32;
                let (a, b) = (s.pcm.frames[idx], s.pcm.frames[idx + 1]);
                out[0] += (a[0] + (b[0] - a[0]) * frac) * s.gain[0];
                out[1] += (a[1] + (b[1] - a[1]) * frac) * s.gain[1];
                s.pos += step;
            }
            true
        });
    }

    fn mix_music(&mut self, n: usize) {
        if self.shared.stop_music.swap(false, Ordering::Relaxed) {
            self.music = None;
        }
        if let Some(track) = self.music_box.take() {
            self.music = Some(MusicVoice {
                track,
                pos: 0.0,
                fade: 0.0,
            });
        }
        let Some(m) = &mut self.music else { return };
        let len = m.track.frames.len();
        if len < 2 {
            return;
        }
        let step = f64::from(m.track.rate) / f64::from(self.out_rate);
        let fade_step = 1.0 / self.out_rate as f32;
        for out in &mut self.music_bus[..n] {
            let idx = m.pos as usize;
            let frac = (m.pos - idx as f64) as f32;
            let (a, b) = (m.track.frames[idx], m.track.frames[(idx + 1) % len]);
            let s = |k: usize| {
                let (x, y) = (f32::from(a[k]), f32::from(b[k]));
                (x + (y - x) * frac) / 32768.0
            };
            out[0] = s(0) * m.fade;
            out[1] = s(1) * m.fade;
            m.fade = (m.fade + fade_step).min(1.0);
            m.pos += step;
            if m.pos >= len as f64 {
                m.pos -= len as f64;
            }
        }
    }

    fn drain_events(&mut self) {
        while let Some(e) = self.events.pop() {
            self.handle(e);
        }
    }

    fn start(&mut self, pcm: Option<Arc<Pcm>>, gain: f32) {
        self.start_at(pcm, [gain; 2], 1.0);
    }

    fn start_at(&mut self, pcm: Option<Arc<Pcm>>, gain: [f32; 2], speed: f64) {
        let Some(pcm) = pcm else { return };
        if self.shots.len() >= MAX_SHOTS {
            self.shots.remove(0);
        }
        self.shots.push(Shot { pcm, pos: 0.0, gain, speed });
    }

    fn handle(&mut self, e: Event) {
        let slot = surface_slot(self.shared.car[0].surface.load(Ordering::Relaxed) as u8, |s| {
            self.bank.impact.get(s).is_some_and(|p| p[0].is_some() || p[1].is_some())
        });
        let b = self.bank.clone();
        match e {
            Event::Checkpoint => {
                let variant = match self.shared.standing.load(Ordering::Relaxed) {
                    1 => b.checkpoint_ahead.clone(),
                    2 => b.checkpoint_late.clone(),
                    _ => None,
                };
                self.start(variant.or_else(|| b.checkpoint.clone()), b.volumes.checkpoint * SHOT_SCALE);
            }
            Event::Lap => match b.lap.clone() {
                Some(p) => self.start(Some(p), b.volumes.lap * SHOT_SCALE),
                None => self.start(b.checkpoint.clone(), b.volumes.checkpoint * SHOT_SCALE),
            },
            Event::Finish => {
                // `RaceFinish.wav` is a silent placeholder in the install (verified, not a decoder problem), so the
                // audible sound at the line is the checkpoint ping, as for every other checkpoint.
                self.start(b.finish.clone(), b.volumes.finish * SHOT_SCALE);
                self.handle(Event::Checkpoint);
            }
            Event::Countdown(n) => {
                let i = 3usize.saturating_sub(usize::from(n));
                let vol = b.volumes.countdown.get(i).copied().unwrap_or(0.5);
                self.start(b.countdown.get(i).cloned().flatten(), vol * SHOT_SCALE);
                if n == 0 {
                    self.start(b.roar.clone(), b.volumes.roar * SHOT_SCALE);
                }
            }
            Event::Respawn => self.start(b.respawn.clone(), b.volumes.respawn * SHOT_SCALE),
            Event::Impact(k) => {
                let pair = b.impact.get(slot).cloned().unwrap_or_default();
                let p = if k > 0.5 { pair[1].clone() } else { pair[0].clone() };
                self.start(p.or_else(|| pair[0].clone()), (0.3 + 0.7 * k) * b.levels.body * SHOT_SCALE);
            }
            Event::Landing(k) => {
                let p = if k > 0.5 { &b.landing[1] } else { &b.landing[0] };
                self.start(p.clone(), (0.25 + 0.75 * k) * b.levels.wheels * SHOT_SCALE);
            }
            Event::Kart { sound, gain, pan, pitch } => {
                let (l, r) = pan_gains(gain * SHOT_SCALE, pan);
                self.start_at(crate::kart::pcm(sound), [l, r], f64::from(pitch));
            }
            Event::Turbo => self.start(b.turbo.clone(), b.volumes.turbo * SHOT_SCALE),
            Event::Horn => {
                if let Some(p) = self.shared.horn.take() {
                    self.custom_horn = Some(p);
                }
                self.start(self.custom_horn.clone().or_else(|| b.horn.clone()), b.volumes.horn * SHOT_SCALE);
            }
            Event::GearChange => {
                if !b.gear_change.is_empty() {
                    self.gear_cycle = (self.gear_cycle + 1) % b.gear_change.len();
                    self.start(Some(b.gear_change[self.gear_cycle].clone()), b.volumes.gear_change * SHOT_SCALE);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bank::SurfaceLoops;
    use crate::desc::Component;
    use crate::sync::spsc;

    fn tone(rate: u32, hz: f32, secs: f32) -> Arc<Pcm> {
        let n = (rate as f32 * secs) as usize;
        let frames = (0..n)
            .map(|i| {
                let v = (i as f32 / rate as f32 * hz * std::f32::consts::TAU).sin() * 0.5;
                [v, v]
            })
            .collect();
        Arc::new(Pcm { rate, frames })
    }

    fn comp(fade: [f32; 4], volume: f32) -> Component {
        Component {
            sample: None,
            flags: 0,
            volume,
            fade,
            pitch: [1.0, 1.0],
            pitch_range: [0.0, 1.0],
        }
    }

    fn test_bank() -> SoundBank {
        let mut b = SoundBank {
            engine: vec![
                Layer { comp: comp([0.0, 0.0, 800.0, 3000.0], 1.0), pcm: tone(48000, 100.0, 1.0) },
                Layer { comp: comp([2000.0, 5000.0, 12000.0, 16000.0], 1.0), pcm: tone(48000, 400.0, 1.0) },
            ],
            checkpoint: Some(tone(48000, 880.0, 0.3)),
            surfaces: vec![SurfaceLoops::default(); 31],
            impact: vec![[None, None]; 31],
            ..Default::default()
        };
        b.countdown = [Some(tone(48000, 300.0, 0.2)), None, None, Some(tone(48000, 600.0, 0.2))];
        b
    }

    fn mixer() -> (Mixer, Arc<Shared>, crate::sync::Producer<Event>) {
        let (p, c) = spsc(32);
        let shared = Arc::new(Shared::default());
        let m = Mixer::new(
            Arc::new(test_bank()),
            48000,
            shared.clone(),
            c,
            Arc::new(Mailbox::default()),
        );
        (m, shared, p)
    }

    fn peak(buf: &[f32]) -> f32 {
        buf.iter().fold(0.0, |a, &b| a.max(b.abs()))
    }

    #[test]
    fn engine_makes_sound_and_scales_with_master() {
        let (mut m, shared, _p) = mixer();
        shared.car[0].rpm.set(1000.0);
        let mut out = vec![0.0; 9600];
        m.render(&mut out, 2);
        assert!(peak(&out[2000..]) > 0.05);
        shared.master.set(0.5);
        let mut quiet = vec![0.0; 9600];
        m.render(&mut quiet, 2);
        assert!(peak(&quiet) < peak(&out));
    }

    #[test]
    fn silent_when_everything_is_zero() {
        let (mut m, shared, _p) = mixer();
        shared.engine.set(0.0);
        shared.car[0].rpm.set(1000.0);
        let mut out = vec![0.0; 4800];
        m.render(&mut out, 2);
        assert_eq!(peak(&out), 0.0);
    }

    #[test]
    fn higher_rpm_shifts_energy_to_the_second_layer() {
        let spectrum = |rpm: f32| {
            let (mut m, shared, _p) = mixer();
            shared.car[0].rpm.set(rpm);
            shared.car[0].load.set(1.0);
            let mut out = vec![0.0; 2 * 3 * 48000];
            m.render(&mut out, 2);
            let corr = |hz: f32| {
                let mut s = 0.0;
                for i in 0..48000 {
                    let ph = i as f32 / 48000.0 * hz * std::f32::consts::TAU;
                    s += out[2 * (i + 24000)] * ph.sin();
                }
                s.abs()
            };
            (corr(100.0), corr(400.0))
        };
        let (low_a, high_a) = spectrum(1000.0);
        let (low_b, high_b) = spectrum(8000.0);
        assert!(low_a > high_a * 5.0, "{low_a} {high_a}");
        assert!(high_b > low_b * 5.0, "{high_b} {low_b}");
    }

    #[test]
    fn event_plays_once_and_ends() {
        let (mut m, shared, mut p) = mixer();
        shared.engine.set(0.0);
        assert!(p.push(Event::Checkpoint));
        let mut out = vec![0.0; 2 * 48000 / 10];
        m.render(&mut out, 2);
        assert!(peak(&out) > 0.05);
        let mut later = vec![0.0; 2 * 48000];
        m.render(&mut later, 2);
        assert_eq!(peak(&later[2 * 24000..]), 0.0);
        assert!(m.shots.is_empty());
    }

    #[test]
    fn countdown_numbers_map_to_their_samples_and_missing_ones_are_skipped() {
        let (mut m, shared, mut p) = mixer();
        shared.engine.set(0.0);
        p.push(Event::Countdown(2));
        let mut out = vec![0.0; 960];
        m.render(&mut out, 2);
        assert_eq!(peak(&out), 0.0);
        p.push(Event::Countdown(3));
        m.render(&mut out, 2);
        assert!(peak(&out) > 0.01);
    }

    #[test]
    fn countdown_follows_the_data_volumes() {
        let level = |n: u8| {
            let (mut m, shared, mut p) = mixer();
            shared.engine.set(0.0);
            p.push(Event::Countdown(n));
            let mut out = vec![0.0; 960];
            m.render(&mut out, 2);
            peak(&out)
        };
        // Same sample (tone), volumes of "3" (0.098) and "go" (0.5) as in the original files.
        let (three, go) = (level(3), level(0));
        assert!((go / three - 0.5 / 0.098).abs() < 0.3, "{three} {go}");
    }

    #[test]
    fn centered_engine_is_equally_loud_on_both_channels() {
        let frames: Vec<[f32; 2]> = (0..48000)
            .map(|i| {
                let ph = i as f32 / 48000.0 * 150.0 * std::f32::consts::TAU;
                [ph.sin() * 0.9, (ph + 0.7).sin() * 0.3]
            })
            .collect();
        let pcm = Arc::new(Pcm { rate: 48000, frames }.centered());
        let bank = SoundBank {
            engine: vec![Layer { comp: comp([0.0, 0.0, 800.0, 3000.0], 1.0), pcm }],
            surfaces: vec![SurfaceLoops::default(); 31],
            impact: vec![[None, None]; 31],
            ..Default::default()
        };
        for channels in [2usize, 6] {
            let (_p, c) = spsc(4);
            let shared = Arc::new(Shared::default());
            shared.car[0].rpm.set(1000.0);
            let mut m = Mixer::new(Arc::new(bank.clone()), 48000, shared, c, Arc::new(Mailbox::default()));
            let mut out = vec![0.0; channels * 48000];
            // Device-sized callbacks, as the live stream does.
            for chunk in out.chunks_mut(channels * 256) {
                m.render(chunk, channels);
            }
            let rms = |c: usize| (out.chunks(channels).skip(4800).map(|f| f64::from(f[c] * f[c])).sum::<f64>()).sqrt();
            assert!(rms(0) > 1.0);
            assert_eq!(out.chunks(channels).map(|f| f[0] == f[1]).filter(|&b| !b).count(), 0);
            assert!((rms(0) - rms(1)).abs() < 1e-9);
        }
    }

    fn skid_bank() -> SoundBank {
        let layer = |volume: f32, hz: f32| Layer { comp: comp([0.3, 0.9, 2.0, 3.0], volume), pcm: tone(48000, hz, 1.0) };
        let mut surfaces = vec![SurfaceLoops::default(); 31];
        surfaces[16].skid = Some(layer(0.8, 300.0));
        let mut skid_front = vec![None; 31];
        skid_front[16] = Some(layer(0.7, 500.0));
        SoundBank { surfaces, skid_front, impact: vec![[None, None]; 31], ..Default::default() }
    }

    fn skid_rms(sliding: [bool; 4], contact: [bool; 4], speed_ms: f32) -> f32 {
        let (_p, c) = spsc(4);
        let shared = Arc::new(Shared::default());
        shared.engine.set(0.0);
        shared.car[0].speed_ms.set(speed_ms);
        shared.car[0].contact.set(1.0);
        shared.car[0].wheels_known.store(true, Ordering::Relaxed);
        let mut bits = 0u32;
        for i in 0..4 {
            bits |= u32::from(sliding[i] && contact[i]) << i | u32::from(contact[i]) << (4 + i);
        }
        shared.car[0].wheel_bits.store(bits, Ordering::Relaxed);
        let mut m = Mixer::new(Arc::new(skid_bank()), 48000, shared, c, Arc::new(Mailbox::default()));
        let mut out = vec![0.0; 2 * 24000];
        for chunk in out.chunks_mut(2 * 256) {
            m.render(chunk, 2);
        }
        (out[2 * 12000..].iter().map(|s| f64::from(s * s)).sum::<f64>() / (2 * 12000) as f64).sqrt() as f32
    }

    #[test]
    fn a_split_screen_car_skids_on_its_side_from_the_flags() {
        // Car 1 of two (split screen), panned right, skidding by the flags only; car 0 drives without a skid.
        let (_p, c) = spsc(4);
        let shared = Arc::new(Shared::default());
        shared.engine.set(0.0);
        shared.vehicles.store(2, Ordering::Relaxed);
        for (k, bits) in [(0, 0xf0u32), (1, 0xff)] {
            let car = &shared.car[k];
            car.speed_ms.set(30.0);
            car.wheels_known.store(true, Ordering::Relaxed);
            car.wheel_bits.store(bits, Ordering::Relaxed);
            car.gain.set(std::f32::consts::FRAC_1_SQRT_2);
            car.pan.set(if k == 0 { -0.6 } else { 0.6 });
        }
        let mut m = Mixer::new(Arc::new(skid_bank()), 48000, shared, c, Arc::new(Mailbox::default()));
        let mut out = vec![0.0; 2 * 24000];
        for chunk in out.chunks_mut(2 * 256) {
            m.render(chunk, 2);
        }
        let rms = |ch: usize| (out.chunks(2).skip(12000).map(|f| f64::from(f[ch] * f[ch])).sum::<f64>() / 12000.0).sqrt() as f32;
        let (left, right) = (rms(0), rms(1));
        let solo = skid_rms([true; 4], [true; 4], 30.0);
        assert!(right > 0.5 * solo, "{right} {solo}");
        assert!(left > 0.0 && left < 0.5 * right, "{left} {right}");
    }

    #[test]
    fn skid_follows_the_physics_flag_per_wheel() {
        let all = [true; 4];
        let both = skid_rms(all, all, 30.0);
        let rear_only = skid_rms([false, false, true, true], all, 30.0);
        let front_only = skid_rms([true, true, false, false], all, 30.0);
        let one = skid_rms([true, false, false, false], all, 30.0);
        assert!(both > rear_only && both > front_only, "{both} {rear_only} {front_only}");
        assert!(rear_only > 0.01 && front_only > 0.01);
        assert!(one < front_only, "{one} {front_only}");
        assert_eq!(skid_rms([false; 4], all, 30.0), 0.0);
    }

    #[test]
    fn skid_needs_ground_contact_and_speed() {
        let air = [false; 4];
        assert_eq!(skid_rms([true; 4], air, 30.0), 0.0);
        assert_eq!(skid_rms([true; 4], [true; 4], 0.5), 0.0);
    }

    #[test]
    fn skid_level_is_the_data_volume() {
        // Rear axle only: 0.8 (component) x 0.8 (wheel file) x one axle's two wheels x SHOT_SCALE x FX_TRIM on a 0.5 sine.
        let bank = skid_bank();
        let rms = skid_rms([false, false, true, true], [true; 4], 30.0);
        let expected = 0.5 / std::f32::consts::SQRT_2 * bank.surfaces[16].skid.as_ref().unwrap().comp.volume * 0.8 * ENGINE_TRIM;
        assert!((rms / expected - 1.0).abs() < 0.08, "{rms} vs {expected}");
    }

    fn skid_rms_slip(ratio: f32, speed: f32) -> f32 {
        let (_p, c) = spsc(4);
        let shared = Arc::new(Shared::default());
        shared.engine.set(0.0);
        shared.car[0].speed_ms.set(30.0);
        shared.car[0].wheels_known.store(true, Ordering::Relaxed);
        shared.car[0].wheel_bits.store(0xff, Ordering::Relaxed);
        for i in 0..4 {
            shared.car[0].wheel_ratio[i].set(ratio);
            shared.car[0].wheel_speed[i].set(speed);
        }
        shared.car[0].slip_known.store(true, Ordering::Relaxed);
        let mut m = Mixer::new(Arc::new(skid_bank()), 48000, shared, c, Arc::new(Mailbox::default()));
        let mut out = vec![0.0; 2 * 24000];
        for chunk in out.chunks_mut(2 * 256) {
            m.render(chunk, 2);
        }
        (out[2 * 12000..].iter().map(|s| f64::from(s * s)).sum::<f64>() / (2 * 12000) as f64).sqrt() as f32
    }

    #[test]
    fn skid_with_slip_data_is_soft() {
        let full = skid_rms_slip(3.0, 20.0);
        assert!(full > 0.05);
        // Just past the grip limit and slow sideways motion are (nearly) silent, in between is in between.
        assert!(skid_rms_slip(1.02, 20.0) < 0.1 * full);
        assert_eq!(skid_rms_slip(3.0, 0.5), 0.0);
        assert_eq!(skid_rms_slip(0.9, 20.0), 0.0);
        let mid = skid_rms_slip(3.0, 6.0);
        assert!(mid > 0.3 * full && mid < 0.7 * full, "{mid} {full}");
        // A huge ratio (hardly loaded wheel) is not louder.
        assert!((skid_rms_slip(200.0, 20.0) / full - 1.0).abs() < 1e-3);
    }

    #[test]
    fn horn_plays_the_bank_horn_or_the_custom_one() {
        let run = |custom: bool| {
            let (mut p, c) = spsc(8);
            let shared = Arc::new(Shared::default());
            shared.engine.set(0.0);
            let mut bank = test_bank();
            bank.horn = Some(tone(48000, 440.0, 0.3));
            if custom {
                shared.horn.post(tone(48000, 880.0, 0.1));
            }
            let mut m = Mixer::new(Arc::new(bank), 48000, shared, c, Arc::new(Mailbox::default()));
            p.push(Event::Horn);
            let mut out = vec![0.0; 2 * 24000];
            m.render(&mut out, 2);
            (peak(&out) > 0.01, out[2 * 10000..].iter().all(|&s| s == 0.0))
        };
        // 0.3 s horn still sounds at frame 10000; the 0.1 s custom one is over.
        assert_eq!(run(false), (true, false));
        assert_eq!(run(true), (true, true));
    }

    #[test]
    fn checkpoint_variants_follow_the_standing() {
        let shot = |standing: u32| {
            let (mut p, c) = spsc(8);
            let shared = Arc::new(Shared::default());
            shared.engine.set(0.0);
            shared.standing.store(standing, Ordering::Relaxed);
            let mut bank = test_bank();
            bank.checkpoint_ahead = Some(tone(48000, 880.0, 0.3));
            bank.checkpoint_late = None;
            let mut m = Mixer::new(Arc::new(bank), 48000, shared, c, Arc::new(Mailbox::default()));
            p.push(Event::Checkpoint);
            let mut out = vec![0.0; 2 * 4800];
            m.render(&mut out, 2);
            m.shots.len()
        };
        // Every standing plays something; "late" without its own file falls back to the plain sound.
        assert_eq!((shot(0), shot(1), shot(2)), (1, 1, 1));
    }

    #[test]
    fn lap_falls_back_to_the_checkpoint_sound() {
        let (mut m, shared, mut p) = mixer();
        shared.engine.set(0.0);
        p.push(Event::Lap);
        let mut out = vec![0.0; 2 * 4800];
        m.render(&mut out, 2);
        assert!(peak(&out) > 0.01);
    }

    #[test]
    fn many_events_do_not_exceed_the_voice_limit() {
        let (mut m, _shared, mut p) = mixer();
        for _ in 0..30 {
            p.push(Event::Checkpoint);
        }
        let mut out = vec![0.0; 960];
        m.render(&mut out, 2);
        assert!(m.shots.len() <= MAX_SHOTS);
        assert!(peak(&out) <= 1.0);
    }

    fn render_cars(setup: impl Fn(&Shared)) -> Vec<f32> {
        let (mut m, shared, _p) = mixer();
        setup(&shared);
        let mut out = vec![0.0; 2 * 9600];
        for chunk in out.chunks_mut(2 * 256) {
            m.render(chunk, 2);
        }
        out
    }

    #[test]
    fn two_equal_cars_at_half_gain_sound_like_one_car() {
        let one = render_cars(|s| s.car[0].rpm.set(1500.0));
        let two = render_cars(|s| {
            s.vehicles.store(2, Ordering::Relaxed);
            for c in &s.car[..2] {
                c.rpm.set(1500.0);
                c.gain.set(0.5);
            }
        });
        assert!(peak(&one) > 0.05);
        assert_eq!(one, two);
    }

    #[test]
    fn a_car_panned_left_is_silent_on_the_right() {
        let out = render_cars(|s| {
            s.vehicles.store(2, Ordering::Relaxed);
            s.car[0].gain.set(0.0);
            s.car[1].rpm.set(1500.0);
            s.car[1].pan.set(-1.0);
        });
        let (left, right): (Vec<f32>, Vec<f32>) = out.chunks(2).map(|f| (f[0], f[1])).unzip();
        assert!(peak(&left) > 0.05);
        assert_eq!(peak(&right), 0.0);
        assert_eq!(pan_gains(1.0, 0.0), (1.0, 1.0));
        assert_eq!(pan_gains(0.5, 0.5), (0.25, 0.5));
    }

    #[test]
    fn cars_beyond_the_count_stay_silent() {
        let out = render_cars(|s| {
            s.car[0].gain.set(0.0);
            s.car[2].rpm.set(1500.0);
        });
        assert_eq!(peak(&out), 0.0);
    }

    #[test]
    fn mono_and_surround_layouts() {
        let (mut m, shared, _p) = mixer();
        shared.car[0].rpm.set(1000.0);
        let mut mono = vec![0.0; 2400];
        m.render(&mut mono, 1);
        assert!(peak(&mono[1200..]) > 0.02);
        let mut six = vec![1.0; 6 * 480];
        m.render(&mut six, 6);
        assert!(six.chunks(6).all(|f| f[2..].iter().all(|&x| x == 0.0)));
    }
}
