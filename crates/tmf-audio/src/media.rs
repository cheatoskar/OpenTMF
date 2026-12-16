//! MediaTracker sound blocks (`tmf_media::Frame::sounds`) and the music/sound volume effect (`Frame::volumes`).
//!
//! The game thread decodes a block's file once (through the caller's reader) and hands the sample to a
//! fixed slot; the audio callback only reads atomics and the slot's mailbox.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use crate::pcm::{self, Pcm};
use crate::sync::{AtomicF32, Mailbox};

pub const MEDIA_SLOTS: usize = 8;
/// A jump of the block position beyond this (seconds, forward) or any step back restarts the sound at the new position.
const SEEK_S: f32 = 0.5;

/// Reads a sound file by the path stored in the clip (relative to the game or user folder); `None` when missing.
pub type SoundReader = Box<dyn FnMut(&str) -> Option<Vec<u8>> + Send>;

struct Slot {
    generation: AtomicU32,
    active: AtomicBool,
    volume: AtomicF32,
    pan: AtomicF32,
    start_s: AtomicF32,
    /// Number of plays; 0 = loop forever.
    plays: AtomicU32,
    sample: Mailbox<Pcm>,
}

pub struct MediaShared {
    slots: [Slot; MEDIA_SLOTS],
    /// Music and sound volume of the clip's music effect block (1 without).
    pub music: AtomicF32,
    pub sound: AtomicF32,
}

impl std::fmt::Debug for MediaShared {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("MediaShared")
    }
}

impl Default for MediaShared {
    fn default() -> Self {
        Self {
            slots: std::array::from_fn(|_| Slot {
                generation: AtomicU32::new(0),
                active: AtomicBool::new(false),
                volume: AtomicF32::new(0.0),
                pan: AtomicF32::new(0.0),
                start_s: AtomicF32::new(0.0),
                plays: AtomicU32::new(1),
                sample: Mailbox::default(),
            }),
            music: AtomicF32::new(1.0),
            sound: AtomicF32::new(1.0),
        }
    }
}

#[derive(Default)]
struct Voice {
    generation: u32,
    pcm: Option<Arc<Pcm>>,
    pos: f64,
    plays_done: u32,
    done: bool,
    gain: f32,
}

/// Audio-thread side.
#[derive(Default)]
pub struct MediaVoices {
    voices: [Voice; MEDIA_SLOTS],
}

impl MediaVoices {
    pub fn mix(&mut self, shared: &MediaShared, bus: &mut [[f32; 2]], out_rate: u32) {
        let n = bus.len();
        for (v, slot) in self.voices.iter_mut().zip(&shared.slots) {
            let generation = slot.generation.load(Ordering::Acquire);
            if generation != v.generation {
                v.generation = generation;
                v.pcm = slot.sample.take().or(v.pcm.take());
                v.pos = v.pcm.as_ref().map_or(0.0, |p| f64::from(slot.start_s.get().max(0.0)) * f64::from(p.rate));
                v.plays_done = 0;
                v.done = false;
            }
            let on = slot.active.load(Ordering::Relaxed) && !v.done && v.pcm.is_some();
            let target = if on { slot.volume.get().max(0.0) } else { 0.0 };
            let Some(pcm) = v.pcm.clone() else { continue };
            if v.gain < 1e-4 && target < 1e-4 {
                v.gain = 0.0;
                continue;
            }
            let len = pcm.frames.len();
            let step = f64::from(pcm.rate) / f64::from(out_rate);
            let pan = slot.pan.get().clamp(-1.0, 1.0);
            let (pl, pr) = ((1.0 - pan).min(1.0), (1.0 + pan).min(1.0));
            let plays = slot.plays.load(Ordering::Relaxed);
            let g0 = v.gain;
            for (i, out) in bus.iter_mut().enumerate() {
                let g = g0 + (target - g0) * ((i + 1) as f32 / n as f32);
                if !v.done {
                    let mut idx = v.pos as usize;
                    if idx + 1 >= len {
                        v.plays_done += 1;
                        if plays == 0 || v.plays_done < plays {
                            v.pos -= len as f64 - 1.0;
                            idx = v.pos as usize;
                        } else {
                            v.done = true;
                        }
                    }
                    if !v.done && idx + 1 < len {
                        let frac = (v.pos - idx as f64) as f32;
                        let (a, b) = (pcm.frames[idx], pcm.frames[idx + 1]);
                        out[0] += (a[0] + (b[0] - a[0]) * frac) * g * pl;
                        out[1] += (a[1] + (b[1] - a[1]) * frac) * g * pr;
                        v.pos += step;
                    }
                }
            }
            v.gain = target;
        }
    }
}

struct Playing {
    track: usize,
    block: usize,
    last_position: f32,
}

/// Game-thread side: decides which blocks start, seek and stop.
pub struct MediaPlayer {
    reader: Option<SoundReader>,
    cache: HashMap<String, Option<Arc<Pcm>>>,
    playing: [Option<Playing>; MEDIA_SLOTS],
}

impl Default for MediaPlayer {
    fn default() -> Self {
        Self { reader: None, cache: HashMap::new(), playing: std::array::from_fn(|_| None) }
    }
}

impl MediaPlayer {
    pub fn set_reader(&mut self, reader: SoundReader) {
        self.reader = Some(reader);
        self.cache.clear();
    }

    /// Decodes the files now (e.g. when the clip is loaded) so no frame has to read from disk.
    pub fn preload<'a>(&mut self, paths: impl IntoIterator<Item = &'a str>) {
        for p in paths {
            self.sample(p);
        }
    }

    fn sample(&mut self, path: &str) -> Option<Arc<Pcm>> {
        if let Some(c) = self.cache.get(path) {
            return c.clone();
        }
        let decoded = self.reader.as_mut().and_then(|r| r(path)).and_then(|b| pcm::decode_any(path, &b).ok()).map(Arc::new);
        self.cache.insert(path.to_string(), decoded.clone());
        decoded
    }

    pub fn frame(&mut self, shared: &MediaShared, frame: &tmf_media::Frame<'_>) {
        shared.music.set(frame.volumes.map_or(1.0, |v| v.music));
        shared.sound.set(frame.volumes.map_or(1.0, |v| v.sound));
        let mut seen = [false; MEDIA_SLOTS];
        for s in &frame.sounds {
            let found = self.playing.iter().position(|p| p.as_ref().is_some_and(|p| p.track == s.track && p.block == s.block));
            let (i, restart) = match found {
                Some(i) => {
                    let last = self.playing[i].as_ref().map_or(0.0, |p| p.last_position);
                    (i, s.position < last || s.position - last > SEEK_S)
                }
                None => {
                    let free = (0..MEDIA_SLOTS).find(|&i| self.playing[i].is_none()).or_else(|| (0..MEDIA_SLOTS).find(|&i| !seen[i]));
                    let Some(i) = free else { continue };
                    (i, true)
                }
            };
            seen[i] = true;
            let slot = &shared.slots[i];
            if restart {
                match self.sample(s.path) {
                    Some(p) => {
                        slot.sample.post(p);
                        slot.start_s.set(s.position);
                        slot.plays.store(if s.looping { 0 } else { s.play_count.max(1) }, Ordering::Relaxed);
                        slot.volume.set(s.volume);
                        slot.pan.set(s.pan);
                        slot.active.store(true, Ordering::Relaxed);
                        slot.generation.fetch_add(1, Ordering::Release);
                    }
                    None => slot.active.store(false, Ordering::Relaxed),
                }
            }
            slot.volume.set(s.volume);
            slot.pan.set(s.pan);
            self.playing[i] = Some(Playing { track: s.track, block: s.block, last_position: s.position });
        }
        for (i, p) in self.playing.iter_mut().enumerate() {
            if !seen[i] && p.take().is_some() {
                shared.slots[i].active.store(false, Ordering::Relaxed);
            }
        }
    }

    /// Stops every media sound and resets the clip's volumes.
    pub fn stop(&mut self, shared: &MediaShared) {
        for (i, p) in self.playing.iter_mut().enumerate() {
            *p = None;
            shared.slots[i].active.store(false, Ordering::Relaxed);
        }
        shared.music.set(1.0);
        shared.sound.set(1.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tmf_media::{Frame, SoundState, Volumes};

    fn wav(seconds: f32) -> Vec<u8> {
        let rate = 48_000u32;
        let n = (seconds * rate as f32) as usize;
        let data: Vec<u8> = (0..n)
            .flat_map(|i| (((i as f32 * 0.05).sin() * 16000.0) as i16).to_le_bytes())
            .collect();
        let mut f = b"RIFF".to_vec();
        f.extend_from_slice(&(36 + data.len() as u32).to_le_bytes());
        f.extend_from_slice(b"WAVEfmt ");
        f.extend_from_slice(&16u32.to_le_bytes());
        f.extend_from_slice(&[1, 0, 1, 0]);
        f.extend_from_slice(&rate.to_le_bytes());
        f.extend_from_slice(&(rate * 2).to_le_bytes());
        f.extend_from_slice(&[2, 0, 16, 0]);
        f.extend_from_slice(b"data");
        f.extend_from_slice(&(data.len() as u32).to_le_bytes());
        f.extend_from_slice(&data);
        f
    }

    fn sound(position: f32, pan: f32, looping: bool, play_count: u32) -> SoundState<'static> {
        SoundState { path: "Sounds/a.wav", position, volume: 1.0, pan, looping, play_count, track: 0, block: 0 }
    }

    fn frame(sounds: Vec<SoundState<'static>>, volumes: Option<Volumes>) -> Frame<'static> {
        Frame {
            camera: None,
            fade: None,
            overlays: vec![],
            time_speed: 1.0,
            game_time: None,
            shake: None,
            volumes,
            colors: None,
            motion_blur: false,
            trails: false,
            ghosts: vec![],
            bloom: None,
            blur_depth: None,
            stereo: None,
            sounds,
            running: true,
        }
    }

    fn setup() -> (MediaPlayer, MediaShared, MediaVoices) {
        let mut p = MediaPlayer::default();
        p.set_reader(Box::new(|path| (path == "Sounds/a.wav").then(|| wav(0.1))));
        (p, MediaShared::default(), MediaVoices::default())
    }

    fn block(v: &mut MediaVoices, s: &MediaShared, frames: usize) -> Vec<[f32; 2]> {
        let mut bus = vec![[0.0; 2]; frames];
        for chunk in bus.chunks_mut(256) {
            v.mix(s, chunk, 48_000);
        }
        bus
    }

    fn rms(b: &[[f32; 2]], c: usize) -> f32 {
        (b.iter().map(|f| f[c] * f[c]).sum::<f32>() / b.len().max(1) as f32).sqrt()
    }

    #[test]
    fn block_starts_pans_and_stops() {
        let (mut p, s, mut v) = setup();
        p.frame(&s, &frame(vec![sound(0.0, -1.0, true, 1)], None));
        let b = block(&mut v, &s, 960);
        assert!(rms(&b[480..], 0) > 0.1 && rms(&b, 1) == 0.0, "{} {}", rms(&b, 0), rms(&b, 1));
        p.frame(&s, &frame(vec![], None));
        block(&mut v, &s, 960);
        assert!(rms(&block(&mut v, &s, 960), 0) == 0.0);
    }

    #[test]
    fn plays_once_unless_looping() {
        let (mut p, s, mut v) = setup();
        p.frame(&s, &frame(vec![sound(0.0, 0.0, false, 1)], None));
        // 0.1 s long: silent after 0.2 s of output.
        let b = block(&mut v, &s, 48_000 / 5);
        assert!(rms(&b[..4000], 0) > 0.1 && rms(&b[8000..], 0) == 0.0);
        let (mut p, s, mut v) = setup();
        p.frame(&s, &frame(vec![sound(0.0, 0.0, true, 1)], None));
        assert!(rms(&block(&mut v, &s, 48_000 / 5)[8000..], 0) > 0.1);
        let (mut p, s, mut v) = setup();
        p.frame(&s, &frame(vec![sound(0.0, 0.0, false, 2)], None));
        let b = block(&mut v, &s, 48_000 / 4);
        assert!(rms(&b[5000..9000], 0) > 0.1 && rms(&b[11000..], 0) == 0.0);
    }

    #[test]
    fn starts_at_the_block_position_and_seeks() {
        let (mut p, s, mut v) = setup();
        p.frame(&s, &frame(vec![sound(0.09, 0.0, false, 1)], None));
        let b = block(&mut v, &s, 4800);
        assert!(rms(&b[..300], 0) > 0.1 && rms(&b[1000..], 0) == 0.0);
        // Position going back restarts the sound.
        p.frame(&s, &frame(vec![sound(0.0, 0.0, false, 1)], None));
        assert!(rms(&block(&mut v, &s, 960)[100..], 0) > 0.1);
    }

    #[test]
    fn missing_file_is_silent_and_volumes_follow_the_frame() {
        let (mut p, s, mut v) = setup();
        let mut missing = sound(0.0, 0.0, true, 1);
        missing.path = "Sounds/none.wav";
        p.frame(&s, &frame(vec![missing], Some(Volumes { music: 0.25, sound: 0.5 })));
        assert_eq!(rms(&block(&mut v, &s, 960), 0), 0.0);
        assert_eq!((s.music.get(), s.sound.get()), (0.25, 0.5));
        p.stop(&s);
        assert_eq!((s.music.get(), s.sound.get()), (1.0, 1.0));
    }
}
