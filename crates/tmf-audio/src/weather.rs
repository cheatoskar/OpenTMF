//! TMVS's weather sound (`tmvs.WeatherSound`, docs/PLUGIN-API.md 8.6): `src/audio.cpp` of TM Vibrant Shaders, ported
//! literally. Rain and storm wind are seamless loops, thunder follows each lightning flash with a delay that grows
//! with its distance. [`Director`] is `audio::update` (game thread), [`WeatherVoices`] the `Mixer` with its output
//! stage (audio callback). TMVS has no damping under roofs or in tunnels, so there is none here.
//!
//! Deviations: TMVS decodes a thunder when it strikes, on a mixer thread of its own; the callback may not allocate, so
//! all recordings are decoded once on a worker thread. The synthesised wind (audio.cpp:270-285), TMVS's fallback for a
//! recording that does not load, is left out: the recordings are part of the binary.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, OnceLock};

use tmf_shaderpack::{TmvsValues, weather::lightning_strike};

use crate::AudioControl;
use crate::sync::{AtomicF32, Mailbox};

/// `kRate`, `kBufferFrames`
const RATE: usize = 44_100;
const BUFFER: usize = 2048;
/// Below this the output stage counts as silent (-120 dB) and the voices stop costing time.
const SILENT: f32 = 1e-6;

macro_rules! sound {
    ($n:literal) => {
        include_bytes!(concat!("../assets/weather/", $n, ".mp3"))
    };
}

const RAIN: &[u8] = sound!("rain");
const WIND: &[u8] = sound!("wind");
/// `kThunderClips`: close (a crack, then the roll), medium, far (a low rumble).
const THUNDER: [&[&[u8]]; 3] = [
    &[sound!("thunder_close1"), sound!("thunder_close2"), sound!("thunder_close3"), sound!("thunder_close4")],
    &[sound!("thunder_medium1"), sound!("thunder_medium2"), sound!("thunder_medium3")],
    &[sound!("thunder_far1"), sound!("thunder_far2"), sound!("thunder_far3")],
];

unsafe extern "C" {
    fn tmf_mp3_decode(data: *const u8, size: usize, pcm: *mut *mut i16, samples: *mut usize, channels: *mut i32, hz: *mut i32) -> i32;
    fn tmf_mp3_free(pcm: *mut i16);
}

/// A decoded recording: stereo at `RATE`, and the gain that brings its loudest moment to a common level.
struct Clip {
    samples: Vec<[i16; 2]>,
    gain: f32,
}

/// audio.cpp:73 `decodeMp3`
fn decode_mp3(data: &[u8]) -> Option<Vec<[i16; 2]>> {
    let (mut pcm, mut samples, mut channels, mut hz) = (std::ptr::null_mut(), 0usize, 0i32, 0i32);
    // SAFETY: `data` is a valid slice for the call; the outputs are written before it returns 0.
    if unsafe { tmf_mp3_decode(data.as_ptr(), data.len(), &mut pcm, &mut samples, &mut channels, &mut hz) } != 0 {
        return None;
    }
    // SAFETY: on success `pcm` points to `samples` decoded values, freed only below.
    let buffer = unsafe { std::slice::from_raw_parts(pcm, samples) };
    let channels = channels as usize;
    let frames = samples / channels;
    let step = f64::from(hz) / RATE as f64;
    let out = (0..(frames as f64 / step) as usize)
        .map(|i| {
            let at = i as f64 * step;
            let a = at as usize;
            let b = if a + 1 < frames { a + 1 } else { a };
            let f = (at - a as f64) as f32;
            std::array::from_fn(|c| {
                let sc = if channels > 1 { c } else { 0 };
                let (va, vb) = (f32::from(buffer[a * channels + sc]), f32::from(buffer[b * channels + sc]));
                (va + (vb - va) * f) as i16
            })
        })
        .collect();
    // SAFETY: `pcm` came from `tmf_mp3_decode` and `buffer` is not used any more.
    unsafe { tmf_mp3_free(pcm) };
    Some(out)
}

/// Loudest 100 ms (rms, 0..1).
fn peak_loudness(samples: &[[i16; 2]]) -> f32 {
    let window = RATE / 10;
    let mut loudest = 0.0f32;
    let mut start = 0;
    while start + window <= samples.len() {
        let sum: f64 = samples[start..start + window]
            .iter()
            .map(|s| {
                let m = (i32::from(s[0]) + i32::from(s[1])) as f32 * (0.5 / 32768.0);
                f64::from(m * m)
            })
            .sum();
        loudest = loudest.max((sum / window as f64).sqrt() as f32);
        start += window / 2;
    }
    loudest
}

impl Clip {
    /// audio.cpp:112 `loadClip`
    fn load(data: &[u8], loudness: f32) -> Result<Clip, String> {
        let samples = decode_mp3(data).filter(|s| s.len() >= RATE).ok_or("weather recording failed to decode")?;
        let peak = peak_loudness(&samples);
        Ok(Clip { samples, gain: if peak > 1e-4 { loudness / peak / 32768.0 } else { 0.0 } })
    }

    /// audio.cpp:170-184, 187-201: blends the last `blend` frames into the start (equal power).
    fn seamless(mut self, blend: usize) -> Clip {
        let n = self.samples.len();
        if n > blend * 3 {
            for i in 0..blend {
                let t = i as f32 / blend as f32;
                let (a, b) = (t.sqrt(), (1.0 - t).sqrt());
                let tail = self.samples[n - blend + i];
                for (s, tail) in self.samples[i].iter_mut().zip(tail) {
                    *s = (f32::from(*s) * a + f32::from(tail) * b).clamp(-32768.0, 32767.0) as i16;
                }
            }
            self.samples.truncate(n - blend);
        }
        self
    }
}

/// Every recording, decoded (about 40 MB); one copy per process, made when the weather sound is first wanted.
pub struct WeatherBank {
    rain: Clip,
    wind: Clip,
    thunder: [Vec<Clip>; 3],
}

impl WeatherBank {
    fn load() -> Result<WeatherBank, String> {
        let group = |clips: &[&[u8]]| clips.iter().map(|c| Clip::load(c, 0.6)).collect::<Result<Vec<_>, _>>();
        Ok(WeatherBank {
            rain: Clip::load(RAIN, 0.08)?.seamless(RATE * 3 / 4),
            wind: Clip::load(WIND, 0.11)?.seamless(RATE * 2),
            thunder: [group(THUNDER[0])?, group(THUNDER[1])?, group(THUNDER[2])?],
        })
    }

    pub(crate) fn shared() -> Result<Arc<WeatherBank>, String> {
        static BANK: OnceLock<Result<Arc<WeatherBank>, String>> = OnceLock::new();
        BANK.get_or_init(|| WeatherBank::load().map(Arc::new)).clone()
    }
}

/// What the game thread hands the callback (`g_rain` .. `g_thunderPan`).
#[derive(Debug, Default)]
pub struct WeatherShared {
    /// Posted once per mixer; until then the callback skips the weather altogether.
    pub(crate) bank: Mailbox<WeatherBank>,
    rain: AtomicF32,
    wind: AtomicF32,
    volume: AtomicF32,
    thunder_serial: AtomicU32,
    thunder_distance: AtomicF32,
    thunder_pan: AtomicF32,
}

#[derive(Clone, Copy, Default)]
struct OnePole {
    a: f32,
    y: f32,
}

impl OnePole {
    fn cutoff(hz: f32) -> OnePole {
        OnePole { a: 1.0 - (-2.0 * std::f32::consts::PI * hz / RATE as f32).exp(), y: 0.0 }
    }
    fn process(&mut self, x: f32) -> f32 {
        self.y += self.a * (x - self.y);
        self.y
    }
}

struct Random(u32);

impl Random {
    /// 0..1
    fn uniform(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        (self.0 >> 8) as f32 * (1.0 / 16777216.0)
    }
}

#[derive(Default)]
struct Voice {
    /// Group and number in [`WeatherBank::thunder`].
    clip: (usize, usize),
    position: f64,
    rate: f64,
    gain: f32,
    side: [f32; 2],
    low: [[OnePole; 2]; 2],
    active: bool,
}

/// audio.cpp:155 `Mixer` and the output stage of `mixer()` (audio.cpp:370-395), read at the device's rate as
/// `exportMix` does (audio.cpp:497-525).
pub(crate) struct WeatherVoices {
    bank: Option<Arc<WeatherBank>>,
    rain_position: usize,
    wind_position: usize,
    rain_level: f32,
    wind_level: f32,
    thunder_level: f32,
    voices: [Voice; 2],
    next_voice: usize,
    last_pick: [usize; 3],
    random: Random,
    serial: u32,
    volume: f32,
    /// `[0]` is the last frame of the buffer before, so the interpolation always has its next frame.
    source: Box<[[f32; 2]]>,
    position: f64,
}

impl WeatherVoices {
    pub(crate) fn new(seed: u32) -> WeatherVoices {
        WeatherVoices {
            bank: None,
            rain_position: 0,
            wind_position: 0,
            rain_level: 0.0,
            wind_level: 0.0,
            thunder_level: 0.0,
            voices: Default::default(),
            next_voice: 0,
            last_pick: [usize::MAX; 3],
            random: Random((seed ^ 0x9E37_79B9) | 1),
            serial: 0,
            volume: 0.0,
            source: vec![[0.0; 2]; BUFFER + 1].into_boxed_slice(),
            position: BUFFER as f64,
        }
    }

    /// The export starts at the live volume instead of rising to it (audio.cpp:479 `exportBegin`).
    pub(crate) fn start_at_volume(&mut self, sh: &WeatherShared) {
        self.volume = sh.volume.get();
    }

    /// Adds the weather to `out` (interleaved, `channels` wide) at `gain`. Leaves `out` untouched while there is none.
    pub(crate) fn mix(&mut self, sh: &WeatherShared, out: &mut [f32], channels: usize, out_rate: u32, gain: f32) {
        if self.bank.is_none() {
            self.bank = sh.bank.take();
            self.serial = sh.thunder_serial.load(Ordering::Acquire);
        }
        let Some(bank) = self.bank.clone() else { return };
        if sh.volume.get() <= 0.0 && self.volume < SILENT && !self.voices.iter().any(|v| v.active) {
            self.volume = 0.0;
            self.serial = sh.thunder_serial.load(Ordering::Acquire);
            return;
        }
        let step = RATE as f64 / f64::from(out_rate);
        for frame in out.chunks_exact_mut(channels) {
            while self.position >= BUFFER as f64 {
                self.fill(&bank, sh);
                self.position -= BUFFER as f64;
            }
            let a = self.position as usize;
            let f = (self.position - a as f64) as f32;
            let (s0, s1) = (self.source[a], self.source[a + 1]);
            let s: [f32; 2] = std::array::from_fn(|c| (s0[c] + (s1[c] - s0[c]) * f) * (32000.0 / 32768.0) * gain);
            if channels == 1 {
                frame[0] = (frame[0] + (s[0] + s[1]) * 0.5).clamp(-1.0, 1.0);
            } else {
                frame[0] = (frame[0] + s[0]).clamp(-1.0, 1.0);
                frame[1] = (frame[1] + s[1]).clamp(-1.0, 1.0);
            }
            self.position += step;
        }
    }

    /// One buffer of the mixer thread (audio.cpp:365-398).
    fn fill(&mut self, bank: &WeatherBank, sh: &WeatherShared) {
        self.source[0] = self.source[BUFFER];
        let serial = sh.thunder_serial.load(Ordering::Acquire);
        if serial != self.serial {
            self.serial = serial;
            self.start_thunder(bank, sh.thunder_distance.get(), sh.thunder_pan.get());
        }
        self.render(bank, sh.rain.get(), sh.wind.get());
        let target = sh.volume.get();
        let (mut sum, mut finite) = (0.0f64, true);
        for v in self.source[1..].iter_mut().flatten() {
            self.volume += (target - self.volume) * 0.0005;
            let x = (*v * self.volume).tanh();
            finite &= x.is_finite();
            *v = if x.is_finite() { x } else { 0.0 };
            sum += f64::from(*v * *v);
        }
        // Safety net (audio.cpp:381-395): a filter that ran away goes out silent and the mixer starts over.
        if !finite || (sum / (BUFFER * 2) as f64).sqrt() > 0.9 {
            self.source[1..].fill([0.0; 2]);
            for v in &mut self.voices {
                v.active = false;
            }
            (self.rain_level, self.wind_level, self.thunder_level, self.volume) = (0.0, 0.0, 0.0, 0.0);
            (self.rain_position, self.wind_position) = (0, 0);
        }
    }

    /// audio.cpp:210 `startThunder`: distance 0 close .. 1 far, pan -0.5 left .. 0.5 right.
    fn start_thunder(&mut self, bank: &WeatherBank, distance: f32, pan: f32) {
        let group = if distance < 0.3 {
            0
        } else if distance < 0.65 {
            1
        } else {
            2
        };
        let count = bank.thunder[group].len();
        // A different recording than last time in this group.
        let mut pick = (self.random.uniform() * count as f32) as usize % count;
        if pick == self.last_pick[group] && count > 1 {
            pick = (pick + 1 + (self.random.uniform() * (count - 1) as f32) as usize) % count;
        }
        self.last_pick[group] = pick;
        // Every strike sounds a bit different: pitch, loudness, and the farther, the duller and lower.
        let rate = (0.9 + 0.18 * f64::from(self.random.uniform())) * (1.0 - 0.08 * f64::from(distance));
        let gain = bank.thunder[group][pick].gain * (1.0 - 0.5 * distance) * (0.85 + 0.3 * self.random.uniform());
        let cutoff = 14000.0 * (1200.0f32 / 14000.0).powf(distance);
        let p = (pan * 1.2).clamp(-0.6, 0.6);
        self.voices[self.next_voice] = Voice {
            clip: (group, pick),
            position: 0.0,
            rate,
            gain,
            side: [(1.0 - p).min(1.0), (1.0 + p).min(1.0)],
            low: [[OnePole::cutoff(cutoff); 2]; 2],
            active: true,
        };
        self.next_voice ^= 1;
    }

    /// audio.cpp:263 `wind` and :290 `render`, one buffer into `source[1..]`.
    fn render(&mut self, bank: &WeatherBank, rain: f32, wind: f32) {
        for out in &mut self.source[1..] {
            *out = [0.0; 2];
            self.wind_level += (wind - self.wind_level) * 0.00003; // ~1 s glide
            if self.wind_level >= 1e-3 {
                let level = self.wind_level.min(2.0).powf(0.8) * bank.wind.gain;
                let s = bank.wind.samples[self.wind_position];
                out[0] += f32::from(s[0]) * level;
                out[1] += f32::from(s[1]) * level;
                self.wind_position = (self.wind_position + 1) % bank.wind.samples.len();
            }
            let mut thunder = [0.0f32; 2];
            for v in &mut self.voices {
                if !v.active {
                    continue;
                }
                let clip = &bank.thunder[v.clip.0][v.clip.1].samples;
                let (n, a) = (clip.len(), v.position as usize);
                if a + 1 >= n {
                    v.active = false;
                    continue;
                }
                let f = (v.position - a as f64) as f32;
                let t = v.position as f32 / RATE as f32;
                let left = (n - a) as f32 / (v.rate * RATE as f64) as f32;
                let env = (t / 0.005).min(1.0) * (left / 1.5).min(1.0); // no clicks, a soft end
                for c in 0..2 {
                    let (s0, s1) = (f32::from(clip[a][c]), f32::from(clip[a + 1][c]));
                    let s = (s0 + (s1 - s0) * f) * v.gain * env;
                    let s = v.low[c][0].process(s);
                    thunder[c] += v.low[c][1].process(s) * v.side[c];
                }
                v.position += v.rate;
            }
            // The thunder masks the rain, as the ear hears it.
            let loud = thunder[0].abs().max(thunder[1].abs());
            self.thunder_level += if loud > self.thunder_level { 0.01 } else { 0.00005 } * (loud - self.thunder_level);
            self.rain_level += (rain - self.rain_level) * 0.00005; // ~0.5 s glide
            let gain = if self.rain_level > 1e-3 {
                self.rain_level.min(2.0).powf(0.7) * 0.9 * bank.rain.gain * (1.0 - 0.35 * (self.thunder_level * 4.0).min(1.0))
            } else {
                0.0
            };
            let r = bank.rain.samples[self.rain_position];
            for c in 0..2 {
                out[c] += f32::from(r[c]) * gain + thunder[c];
            }
            self.rain_position = (self.rain_position + 1) % bank.rain.samples.len();
        }
    }
}

#[derive(Clone, Copy)]
struct Pending {
    at: f32,
    distance: f32,
    pan: f32,
}

/// audio.cpp:535 `audio::update`: volumes and fades per frame, and the thunder after each flash of the effects' clock.
#[derive(Default)]
pub struct Director {
    fade: f32,
    last_slot: Option<i32>,
    pending: [Option<Pending>; 4],
    requested: bool,
}

/// TMVS moves its fade by 5 % per presented frame; ours per 1/60 s, so it does not depend on the frame rate.
const FADE_RATE: f32 = 60.0;

impl Director {
    /// `values`: the pack's TMVS values, `None` while the TMVS chain is off. `time`: the effects' clock (the one the
    /// flashes on screen follow). `audible`: the race is on screen and the game may sound.
    pub fn update(&mut self, audio: &mut AudioControl, values: Option<&TmvsValues>, time: f32, dt: f32, audible: bool) {
        let get = |k: &str| values.map_or(0.0, |v| v.get(k));
        let (sound, rain, lightning, snow) = (get("WeatherSound"), get("Rain"), get("Lightning"), get("Snow"));
        let wanted = sound > 0.0 && (rain > 0.0 || lightning > 0.0 || snow > 0.0);
        if !self.requested {
            if !wanted {
                return;
            }
            self.requested = true;
            audio.request_weather();
        }
        let audible = audible && wanted;
        self.fade += (if audible { 1.0 } else { 0.0 } - self.fade) * (1.0 - 0.95f32.powf(dt.max(0.0) * FADE_RATE));
        if !audible && self.fade < 1e-4 {
            self.fade = 0.0;
        }
        self.push(audio, sound, rain, snow, get("Wind"));
        self.thunder(audio, lightning, time, audible);
    }

    /// The video export: at full volume from its first sample, everything decoded before it starts.
    pub fn begin_export(&mut self, audio: &mut AudioControl, values: &TmvsValues) -> Result<(), String> {
        self.requested = true;
        self.fade = 1.0;
        audio.load_weather()?;
        self.push(audio, values.get("WeatherSound"), values.get("Rain"), values.get("Snow"), values.get("Wind"));
        Ok(())
    }

    fn push(&self, audio: &AudioControl, sound: f32, rain: f32, snow: f32, wind: f32) {
        let sh = audio.weather_shared();
        sh.rain.set(rain);
        sh.wind.set(if snow > 0.0 { snow.min(2.0) * (0.4 + wind) } else { 0.0 });
        sh.volume.set(sound * self.fade);
    }

    /// The real 3 s per kilometre would be up to 20 s: compressed to 0.4 .. 5.4 s.
    fn thunder(&mut self, audio: &AudioControl, lightning: f32, time: f32, audible: bool) {
        let slot = time.floor() as i32;
        // A clock that jumps back forgets the thunders still waiting: they come again with their strikes.
        if self.last_slot.is_some_and(|l| l >= 0 && slot < l) {
            self.pending = [None; 4];
        }
        let last = self.last_slot.filter(|&l| l >= 0 && slot >= l && slot <= l + 5).unwrap_or(slot - 1);
        for k in last + 1..=slot {
            let Some(s) = lightning_strike(k, lightning) else { continue };
            if let Some(free) = self.pending.iter_mut().find(|p| p.is_none()) {
                *free = Some(Pending { at: s.start + 0.4 + s.distance * 5.0, distance: s.distance, pan: s.side });
            }
        }
        self.last_slot = Some(slot);
        for slot in &mut self.pending {
            let Some(p) = slot.filter(|p| time >= p.at) else { continue };
            if time - p.at < 1.0 && audible {
                let sh = audio.weather_shared();
                sh.thunder_distance.set(p.distance);
                sh.thunder_pan.set(p.pan);
                sh.thunder_serial.fetch_add(1, Ordering::Release);
            }
            *slot = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bank::{SoundBank, SurfaceLoops};
    use crate::{OfflineEngine, Volumes};

    fn values(v: &[(&str, f32)]) -> TmvsValues {
        let mut t = TmvsValues::default();
        for (k, x) in v {
            t.set(k, [*x, 0.0, 0.0, 0.0]);
        }
        t
    }

    /// An engine whose own sounds are not silent (a looping tone as the wind of a driving car).
    fn engine() -> OfflineEngine {
        let tone = (0..4800).map(|i| [(i as f32 * 0.1).sin() * 0.3; 2]).collect();
        let bank = SoundBank {
            wind: Some(Arc::new(crate::pcm::Pcm { rate: 48000, frames: tone })),
            surfaces: vec![SurfaceLoops::default(); 31],
            impact: vec![[None, None]; 31],
            ..Default::default()
        };
        let mut e = OfflineEngine::from_bank(bank, 48000);
        e.set_volumes(Volumes { master: 0.8, engine: 1.0, effects: 1.0, music: 0.0 });
        let mut s = tmf_scene::SimSnapshot::default();
        s.car.signed_speed = 90.0;
        e.update(&s);
        e
    }

    fn rms(x: &[f32]) -> f32 {
        (x.iter().map(|v| v * v).sum::<f32>() / x.len().max(1) as f32).sqrt()
    }

    /// `secs` at 60 frames a second; per frame `f(time)` gives the values and whether the race is audible.
    fn run(e: &mut OfflineEngine, d: &mut Director, from: f32, secs: f32, f: impl Fn(f32) -> (Option<TmvsValues>, bool)) -> Vec<f32> {
        let mut out = Vec::new();
        for i in 0..(secs * 60.0) as usize {
            let t = from + i as f32 / 60.0;
            let (v, audible) = f(t);
            d.update(&mut e.control, v.as_ref(), t, 1.0 / 60.0, audible);
            e.render(800, &mut out);
        }
        out
    }

    /// The mix without a [`Director`], in the same steps as [`run`].
    fn untouched(secs: usize) -> Vec<f32> {
        let (mut e, mut out) = (engine(), Vec::new());
        for _ in 0..secs * 60 {
            e.render(800, &mut out);
        }
        out
    }

    #[test]
    fn without_the_key_the_mix_is_bit_identical() {
        let plain = untouched(2);
        assert!(rms(&plain) > 0.01);
        let rain_only = values(&[("Rain", 1.0), ("Lightning", 1.0)]);
        let sound_only = values(&[("WeatherSound", 1.0)]);
        let off = values(&[("Rain", 1.0), ("WeatherSound", 0.0)]);
        for v in [None, Some(rain_only), Some(sound_only), Some(off)] {
            let out = run(&mut engine(), &mut Director::default(), 0.0, 2.0, |_| (v, true));
            assert!(out.iter().zip(&plain).all(|(a, b)| a.to_bits() == b.to_bits()));
        }
    }

    #[test]
    fn switched_off_again_the_mix_is_bit_identical_after_the_fade() {
        let on = values(&[("Rain", 1.0), ("WeatherSound", 0.45)]);
        let (mut e, mut d) = (engine(), Director::default());
        e.control.load_weather().unwrap();
        let plain = untouched(6);
        let mut out = run(&mut e, &mut d, 0.0, 3.0, |_| (Some(on), true));
        assert!(out.iter().zip(&plain).any(|(a, b)| a != b));
        out.extend(run(&mut e, &mut d, 3.0, 3.0, |_| (None, true)));
        let tail = 2 * 800 * 60 * 5;
        assert!(out[tail..].iter().zip(&plain[tail..]).all(|(a, b)| a.to_bits() == b.to_bits()));
    }

    #[test]
    fn rain_and_storm_wind_have_the_levels_of_tmvs() {
        // The loudest 100 ms of the loops are brought to 0.08 and 0.11, times the amount's curve and the volume.
        for (set, loudest) in [(values(&[("Rain", 1.0), ("WeatherSound", 1.0)]), 0.08 * 0.9), (values(&[("Snow", 1.0), ("Wind", 0.6), ("WeatherSound", 1.0)]), 0.11)] {
            let mut e = engine();
            e.set_volumes(Volumes { master: 1.0, engine: 0.0, effects: 0.0, music: 0.0 });
            e.control.load_weather().unwrap();
            let out = run(&mut e, &mut Director::default(), 0.0, 52.0, |_| (Some(set), true));
            let peak = out[2 * 48000 * 4..].chunks(9600).map(rms).fold(0.0, f32::max);
            assert!(peak > 0.6 * loudest && peak < 1.25 * loudest, "{peak} {loudest}");
        }
    }

    #[test]
    fn silent_in_the_background_and_follows_the_master_volume() {
        let v = values(&[("Rain", 2.0), ("WeatherSound", 1.0)]);
        let mut e = engine();
        e.set_volumes(Volumes { master: 1.0, engine: 0.0, effects: 0.0, music: 0.0 });
        e.control.load_weather().unwrap();
        let mut d = Director::default();
        assert!(rms(&run(&mut e, &mut d, 0.0, 3.0, |_| (Some(v), true))[2 * 48000 * 2..]) > 0.01);
        let away = run(&mut e, &mut d, 3.0, 5.0, |_| (Some(v), false));
        assert!(away[2 * 48000 * 4..].iter().all(|&s| s == 0.0));
        run(&mut e, &mut d, 8.0, 2.0, |_| (Some(v), true));
        e.set_volumes(Volumes { master: 0.0, engine: 0.0, effects: 0.0, music: 0.0 });
        assert!(run(&mut e, &mut d, 10.0, 0.5, |_| (Some(v), true)).iter().all(|&s| s == 0.0));
    }

    #[test]
    fn thunder_follows_its_flash_after_the_distance_delay() {
        let v = values(&[("Lightning", 1.0), ("WeatherSound", 1.0)]);
        let strike = (100..).find_map(|k| lightning_strike(k, 1.0).filter(|_| (k - 7..k).all(|j| lightning_strike(j, 1.0).is_none()))).unwrap();
        let at = strike.start + 0.4 + strike.distance * 5.0;
        let mut e = engine();
        e.set_volumes(Volumes { master: 1.0, engine: 0.0, effects: 0.0, music: 0.0 });
        e.control.load_weather().unwrap();
        let from = strike.slot as f32 - 1.0;
        let out = run(&mut e, &mut Director::default(), from, at - from + 2.0, |_| (Some(v), true));
        let first = from + out.iter().position(|s| s.abs() > 1e-4).unwrap() as f32 / 96000.0;
        // Up to one mixer buffer (46 ms) and one frame late, plus the recording's own quiet start.
        assert!(first >= at - 0.02 && first < at + 0.5, "{first} {at}");
    }

    #[test]
    fn a_clock_that_jumps_back_forgets_waiting_thunder() {
        let strike = (100..).find_map(|k| lightning_strike(k, 1.0).filter(|s| s.distance > 0.3)).unwrap();
        let v = values(&[("Lightning", 1.0), ("WeatherSound", 1.0)]);
        let (mut e, mut d) = (engine(), Director::default());
        d.requested = true;
        d.update(&mut e.control, Some(&v), strike.start, 0.01, true);
        assert!(d.pending.iter().any(Option::is_some));
        d.update(&mut e.control, Some(&v), strike.start - 50.0, 0.01, true);
        assert!(d.pending.iter().flatten().all(|p| p.at < strike.start - 40.0));
    }

    /// TMVS `renderWav` (audio.cpp:613): 60 s of rain with six thunders, or the storm wind, for the sample comparison
    /// with the C++ original. `TMF_WEATHER_WAV=<folder>`: raw i16 stereo files.
    #[test]
    #[ignore]
    fn renders_like_render_wav() {
        let dir = std::path::PathBuf::from(std::env::var("TMF_WEATHER_WAV").expect("TMF_WEATHER_WAV"));
        const THUNDERS: [(f32, f32, f32); 6] = [(2.0, 0.1, -0.3), (11.0, 0.5, 0.4), (20.0, 0.9, 0.0), (29.0, 0.2, 0.35), (37.0, 0.75, -0.4), (46.0, 0.0, 0.1)];
        let bank = WeatherBank::shared().unwrap();
        for (name, rain, wind, volume) in [("rain", 1.0, 0.0, 0.45), ("storm", 2.0, 0.0, 1.0), ("snow", 0.0, 1.5, 0.45)] {
            let mut m = WeatherVoices::new(12345);
            let (mut started, mut pcm) = (0, Vec::new());
            for frame in (0..RATE * 60).step_by(BUFFER) {
                if started < 6 && frame as f32 / RATE as f32 >= THUNDERS[started].0 && rain > 0.0 {
                    m.start_thunder(&bank, THUNDERS[started].1, THUNDERS[started].2);
                    started += 1;
                }
                m.render(&bank, rain, wind);
                pcm.extend(m.source[1..].iter().flatten().flat_map(|v| (((v * volume).tanh() * 32000.0) as i16).to_le_bytes()));
            }
            std::fs::write(dir.join(format!("{name}.rust.raw")), pcm).unwrap();
        }
    }
}
