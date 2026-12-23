//! Music: where the original keeps its tracks, decoding, and the deck that loops and crossfades
//! them on the audio thread.
//!
//! Sources (loose files under GameData of the local install unless noted):
//! - menus: `MenuMusics\Trackmania Forever - Menu.ogg`;
//! - race: every `*.ogg` in `Skins\<Environment>\Music\Race\` (Stadium has three remixes; how the
//!   original chooses among several is not verified, [`pick`] is our stand-in);
//! - a track's own music (`CGameCtnChallenge` custom music) by its relative path, e.g.
//!   `ChallengeMusics\Trackmania Forever - HeartBeat.ogg` (in the Game pack).
//!
//! `CGameCtnDecorationAudio` (`<Env>\ConstructionDecorationAudio\*.TMDecorationAudio.Gbx`) does not
//! name music: it references the ambient loop (`AmbStadium.Sound.gbx` …) and the reverb
//! environments only.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use tmf_pak::PackSet;

use crate::pcm;
use crate::sync::{Consumer, Mailbox, Producer, spsc};

pub const MENU_MUSIC: &str = "MenuMusics\\Trackmania Forever - Menu.ogg";

/// Where a music file lives. `Game` paths go through [`PackSet::read`] (packs, then loose GameData).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum MusicSource {
    Game(String),
    File(PathBuf),
}

impl MusicSource {
    pub fn read(&self, set: &PackSet) -> Result<Vec<u8>, String> {
        match self {
            MusicSource::Game(p) => set.read(p).map_err(|e| format!("{p}: {e}")),
            MusicSource::File(p) => std::fs::read(p).map_err(|e| format!("{}: {e}", p.display())),
        }
    }

    pub fn name(&self) -> String {
        let s = match self {
            MusicSource::Game(p) => p.rsplit(['\\', '/']).next().unwrap_or(p).to_string(),
            MusicSource::File(p) => p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
        };
        s.trim().to_string()
    }
}

pub fn menu_music(set: &PackSet) -> Option<MusicSource> {
    set.locate(MENU_MUSIC).map(|_| MusicSource::Game(MENU_MUSIC.into()))
}

/// Race tracks of an environment (pack name: Stadium, Speed, Alpine, Rally, Bay, Coast, Island),
/// sorted by file name.
pub fn race_music(set: &PackSet, environment: &str) -> Vec<MusicSource> {
    let rel = format!("Skins\\{environment}\\Music\\Race");
    let Some(dir) = set.loose_dir(&rel) else { return Vec::new() };
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .map(|rd| {
            rd.flatten()
                .filter(|e| e.path().is_file())
                .filter_map(|e| e.file_name().to_str().map(str::to_string))
                .filter(|n| n.to_ascii_lowercase().ends_with(".ogg"))
                .collect()
        })
        .unwrap_or_default();
    names.sort_by_key(|n| n.trim().to_ascii_lowercase());
    names.into_iter().map(|n| MusicSource::Game(format!("{rel}\\{n}"))).collect()
}

/// One of `tracks`, stable for the same `seed` (e.g. a hash of the track UID, or a counter).
pub fn pick(tracks: &[MusicSource], seed: u64) -> Option<&MusicSource> {
    if tracks.is_empty() {
        return None;
    }
    let mut x = seed.wrapping_add(0x9e37_79b9_7f4a_7c15);
    x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    x ^= x >> 31;
    tracks.get((x % tracks.len() as u64) as usize)
}

/// The music of a race. A track's own music (chunk `0x03043024`, see `tmf_gbx::custom_music`) wins when
/// its file exists and is an `.ogg` (the old `.mux` files are not decodable); otherwise one of the
/// environment's `Skins\<Environment>\Music\Race` tracks, chosen by `seed`. Whether the original picks
/// at random per race or by another rule is not readable from the data.
pub fn pick_race_music(
    set: &PackSet,
    environment: &str,
    custom: Option<&str>,
    user_dirs: &[PathBuf],
    seed: u64,
) -> Option<MusicSource> {
    track_music(set, custom, user_dirs).or_else(|| pick(&race_music(set, environment), seed).cloned())
}

/// A track's own music if its file exists and is an `.ogg`.
pub fn track_music(set: &PackSet, custom: Option<&str>, user_dirs: &[PathBuf]) -> Option<MusicSource> {
    custom
        .filter(|p| p.trim().to_ascii_lowercase().ends_with(".ogg"))
        .and_then(|p| challenge_music(set, p.trim(), user_dirs))
}

/// Songs are decoded as a whole (about ten times the file size).
const OWN_SONG_MAX_BYTES: u64 = 24 << 20;

/// The player's own race songs: every `.ogg` of one folder, shuffled, none again before all others have played.
/// An addition to the original.
pub struct OwnMusic {
    dir: Option<PathBuf>,
    /// Songs left in this round, next one last.
    queue: Vec<PathBuf>,
    last: Option<PathBuf>,
    broken: Vec<PathBuf>,
    seed: u64,
}

impl OwnMusic {
    pub fn new(dir: Option<PathBuf>) -> OwnMusic {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
        OwnMusic { dir, queue: Vec::new(), last: None, broken: Vec::new(), seed: now.map_or(1, |d| d.as_nanos() as u64) }
    }

    fn songs(&self) -> Vec<PathBuf> {
        let Some(entries) = self.dir.as_ref().and_then(|d| std::fs::read_dir(d).ok()) else { return Vec::new() };
        let mut songs: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("ogg")) && !self.broken.contains(p))
            .filter(|p| std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.len() <= OWN_SONG_MAX_BYTES))
            .collect();
        songs.sort();
        songs
    }

    /// The next song; reads the folder, so files added meanwhile join the next round.
    #[allow(clippy::should_implement_trait)]
    pub fn next(&mut self) -> Option<MusicSource> {
        let songs = self.songs();
        self.queue.retain(|p| songs.contains(p));
        if self.queue.is_empty() {
            self.queue = songs;
            for i in (1..self.queue.len()).rev() {
                self.seed = self.seed.wrapping_mul(0x5851_f42d_4c95_7f2d).wrapping_add(0x1405_7b7e_f767_814f);
                self.queue.swap(i, ((self.seed >> 33) % (i as u64 + 1)) as usize);
            }
            if self.queue.len() > 1 && self.queue.last() == self.last.as_ref() {
                self.queue.rotate_right(1);
            }
        }
        self.last = self.queue.pop();
        self.last.clone().map(MusicSource::File)
    }

    /// `playing` is an own song that is about to end or cannot be played: time for [`OwnMusic::next`].
    pub fn advance(&mut self, playing: &MusicSource, music: &MusicControl) -> bool {
        let MusicSource::File(path) = playing else { return false };
        if self.last.as_ref() != Some(path) || music.current() != Some(playing) {
            return false;
        }
        if music.failed() {
            self.broken.push(path.clone());
            return true;
        }
        music.ending()
    }
}

/// Menu tracks: `GameData\MenuMusics` plus the user's `MenuMusics` folders (the game lists
/// `MenuMusics\` among its user folders), sorted by file name.
pub fn menu_music_tracks(set: &PackSet, user_dirs: &[PathBuf]) -> Vec<MusicSource> {
    let mut out: Vec<MusicSource> = menu_music(set).into_iter().collect();
    for d in user_dirs {
        let Some(dir) = tmf_paths::resolve_ci(d, "MenuMusics") else { continue };
        let Ok(rd) = std::fs::read_dir(dir) else { continue };
        let mut files: Vec<PathBuf> = rd
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_file() && p.extension().is_some_and(|x| x.eq_ignore_ascii_case("ogg")))
            .collect();
        files.sort();
        out.extend(files.into_iter().map(MusicSource::File));
    }
    out
}

/// A track's own music (`rel` as stored in the challenge, e.g. `ChallengeMusics\x.ogg`): the game
/// data first, then the user folders (`Documents\TrackMania`), read-only.
pub fn challenge_music(set: &PackSet, rel: &str, user_dirs: &[PathBuf]) -> Option<MusicSource> {
    if rel.trim().is_empty() {
        return None;
    }
    if set.locate(rel).is_some() {
        return Some(MusicSource::Game(rel.into()));
    }
    user_dirs
        .iter()
        .find_map(|d| tmf_paths::resolve_ci(d, rel))
        .filter(|p| p.is_file())
        .map(MusicSource::File)
}

/// Decoded music, 16 bit to keep multi-minute tracks small (a 4-minute track is ~40 MB).
pub struct MusicTrack {
    pub rate: u32,
    pub frames: Vec<[i16; 2]>,
}

impl MusicTrack {
    pub fn decode(path_hint: &str, bytes: &[u8]) -> Result<MusicTrack, String> {
        let p = pcm::decode_any(path_hint, bytes)?;
        let frames = p.frames.iter().map(|f| [to_i16(f[0]), to_i16(f[1])]).collect();
        Ok(MusicTrack { rate: p.rate, frames })
    }

    pub fn load(set: &PackSet, src: &MusicSource) -> Result<MusicTrack, String> {
        let hint = match src {
            MusicSource::Game(p) => p.clone(),
            MusicSource::File(p) => p.to_string_lossy().into_owned(),
        };
        Self::decode(&hint, &src.read(set)?)
    }

    pub fn duration_s(&self) -> f64 {
        if self.rate == 0 { 0.0 } else { self.frames.len() as f64 / f64::from(self.rate) }
    }
}

fn to_i16(v: f32) -> i16 {
    (v * 32767.0).clamp(-32768.0, 32767.0) as i16
}

/// A request for the deck: start `track` (looping), or fade out when `None`.
pub struct Cue {
    pub track: Option<Arc<MusicTrack>>,
    pub fade_s: f32,
    /// Request number of [`MusicControl`].
    generation: u64,
}

/// A song counts as ending this long before its end, so that the next one can be decoded.
const ENDING_S: f64 = 3.0;

const OUTGOING: usize = 2;
const RETIRE_QUEUE: usize = 16;
const VOLUME_SMOOTHING_S: f32 = 0.02;

struct Voice {
    cue: Arc<Cue>,
    pos: f64,
    /// Envelope position 0..1; the gain is `sin(x * pi/2)` (equal-power crossfade).
    x: f32,
    /// Change of `x` per output frame (negative while fading out).
    dx: f32,
}

/// Game-thread side of a [`MusicDeck`]: posts cues and frees tracks the audio thread let go of.
pub struct MusicControl {
    cues: Arc<Mailbox<Cue>>,
    retired: Consumer<usize>,
    volume: Arc<crate::sync::AtomicF32>,
    /// Bumped by every request; a background decode only posts if it is still the latest.
    generation: Arc<AtomicU64>,
    /// Request whose track is about to end, set by the deck.
    ending: Arc<AtomicU64>,
    /// Request whose file could not be decoded.
    failed: Arc<AtomicU64>,
    current: Option<MusicSource>,
}

impl MusicControl {
    /// Crossfades to `track` over `fade_s` seconds (0 = cut).
    pub fn play(&mut self, track: Arc<MusicTrack>, fade_s: f32) {
        self.collect();
        let generation = self.generation.fetch_add(1, Ordering::AcqRel) + 1;
        self.current = None;
        self.cues.post(Arc::new(Cue { track: Some(track), fade_s, generation }));
    }

    /// Reads `src` now (fast), decodes it on a worker thread (about a second for a menu track)
    /// and then crossfades to it. Asking for the source that is already playing does nothing,
    /// so this can be called every frame with the wanted music.
    pub fn play_source(&mut self, set: &PackSet, src: &MusicSource, fade_s: f32) -> Result<(), String> {
        self.collect();
        if self.current.as_ref() == Some(src) {
            return Ok(());
        }
        let bytes = src.read(set);
        let generation = self.generation.fetch_add(1, Ordering::AcqRel) + 1;
        self.current = Some(src.clone());
        let bytes = bytes.inspect_err(|_| self.failed.store(generation, Ordering::Release))?;
        let hint = match src {
            MusicSource::Game(p) => p.clone(),
            MusicSource::File(p) => p.to_string_lossy().into_owned(),
        };
        let (cues, latest, failed) = (self.cues.clone(), self.generation.clone(), self.failed.clone());
        std::thread::Builder::new()
            .name("tmf-music-decode".into())
            .spawn(move || match MusicTrack::decode(&hint, &bytes) {
                Ok(t) if latest.load(Ordering::Acquire) == generation => {
                    cues.post(Arc::new(Cue { track: Some(Arc::new(t)), fade_s, generation }));
                }
                Ok(_) => {}
                Err(e) => {
                    failed.store(generation, Ordering::Release);
                    eprintln!("music {hint}: {e}");
                }
            })
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    /// The source last asked for with [`MusicControl::play_source`] (may still be decoding).
    pub fn current(&self) -> Option<&MusicSource> {
        self.current.as_ref()
    }

    /// The track last asked for is in its last seconds.
    pub fn ending(&self) -> bool {
        self.current.is_some() && self.ending.load(Ordering::Acquire) == self.generation.load(Ordering::Acquire)
    }

    /// The source last asked for could not be read or decoded; the previous music plays on.
    pub fn failed(&self) -> bool {
        self.current.is_some() && self.failed.load(Ordering::Acquire) == self.generation.load(Ordering::Acquire)
    }

    pub fn stop(&mut self, fade_s: f32) {
        self.collect();
        let generation = self.generation.fetch_add(1, Ordering::AcqRel) + 1;
        self.current = None;
        self.cues.post(Arc::new(Cue { track: None, fade_s, generation }));
    }

    /// 0..1, normally master × music volume; ramped on the audio thread.
    pub fn set_volume(&mut self, v: f32) {
        self.collect();
        self.volume.set(v.clamp(0.0, 1.0));
    }

    /// Drops cues (and with them decoded tracks) the deck has finished with. Called by the other
    /// methods; call it yourself only if none of them runs for a long time.
    pub fn collect(&mut self) {
        while let Some(p) = self.retired.pop() {
            // SAFETY: the deck sends each pointer from `Arc::into_raw` exactly once.
            drop(unsafe { Arc::from_raw(p as *const Cue) });
        }
    }
}

/// Audio-thread side: loops the current track and fades the previous ones out. Never allocates
/// or frees; finished cues go back to [`MusicControl`].
pub struct MusicDeck {
    cues: Arc<Mailbox<Cue>>,
    retire: Producer<usize>,
    volume: Arc<crate::sync::AtomicF32>,
    gain: f32,
    current: Option<Voice>,
    outgoing: [Option<Voice>; OUTGOING],
    ending: Arc<AtomicU64>,
    rate: u32,
}

pub fn deck(out_rate: u32) -> (MusicControl, MusicDeck) {
    let cues = Arc::new(Mailbox::default());
    let (tx, rx) = spsc(RETIRE_QUEUE);
    let volume = Arc::new(crate::sync::AtomicF32::new(0.5));
    let ending = Arc::new(AtomicU64::new(0));
    (
        MusicControl { cues: cues.clone(), retired: rx, volume: volume.clone(), generation: Arc::new(AtomicU64::new(0)), ending: ending.clone(), failed: Arc::new(AtomicU64::new(0)), current: None },
        MusicDeck { cues, retire: tx, gain: volume.get(), volume, current: None, outgoing: [None, None], ending, rate: out_rate.max(1) },
    )
}

impl MusicDeck {
    fn retire(&mut self, v: Voice) {
        let p = Arc::into_raw(v.cue) as usize;
        if !self.retire.push(p) {
            // Queue full (control side not collecting): free here rather than leak.
            // SAFETY: `p` came from `Arc::into_raw` just above and was not handed out.
            drop(unsafe { Arc::from_raw(p as *const Cue) });
        }
    }

    fn per_frame(&self, fade_s: f32) -> f32 {
        if fade_s <= 0.0 { 1.0 } else { 1.0 / (fade_s * self.rate as f32) }
    }

    fn accept(&mut self, cue: Arc<Cue>) {
        let dx = self.per_frame(cue.fade_s);
        if let Some(mut v) = self.current.take() {
            v.dx = -dx;
            let slot = match self.outgoing.iter().position(Option::is_none) {
                Some(i) => i,
                None => {
                    // Three fades at once: cut the quietest outgoing voice.
                    let i = (0..OUTGOING)
                        .min_by(|&a, &b| {
                            let xa = self.outgoing[a].as_ref().map_or(0.0, |v| v.x);
                            let xb = self.outgoing[b].as_ref().map_or(0.0, |v| v.x);
                            xa.total_cmp(&xb)
                        })
                        .unwrap_or(0);
                    if let Some(old) = self.outgoing[i].take() {
                        self.retire(old);
                    }
                    i
                }
            };
            self.outgoing[slot] = Some(v);
        }
        if cue.track.is_some() {
            let x = if cue.fade_s <= 0.0 { 1.0 } else { 0.0 };
            self.current = Some(Voice { cue, pos: 0.0, x, dx });
        } else {
            self.retire(Voice { cue, pos: 0.0, x: 0.0, dx: 0.0 });
        }
    }

    pub fn is_playing(&self) -> bool {
        self.current.is_some()
    }

    /// Adds the music into interleaved `out` (`channels` per frame; mono gets the mid signal).
    pub fn render_add(&mut self, out: &mut [f32], channels: usize) {
        if let Some(c) = self.cues.take() {
            self.accept(c);
        }
        let channels = channels.max(1);
        let frames = out.len() / channels;
        let target = self.volume.get();
        let k = 1.0 - (-(frames as f32) / (VOLUME_SMOOTHING_S * self.rate as f32)).exp();
        let g0 = self.gain;
        let g1 = g0 + (target - g0) * k;
        self.gain = g1;
        let rate = self.rate;
        let mut done: [bool; OUTGOING + 1] = [false; OUTGOING + 1];
        for (slot, voice) in std::iter::once(&mut self.current).chain(self.outgoing.iter_mut()).enumerate() {
            let Some(v) = voice.as_mut() else { continue };
            done[slot] = mix_voice(v, out, channels, frames, rate, g0, g1);
        }
        if let Some(v) = &self.current
            && let Some(t) = &v.cue.track
            && t.duration_s() - v.pos / f64::from(t.rate.max(1)) < ENDING_S.min(t.duration_s() * 0.5)
        {
            self.ending.store(v.cue.generation, Ordering::Release);
        }
        if done[0]
            && let Some(v) = self.current.take()
        {
            self.retire(v);
        }
        for i in 0..OUTGOING {
            if done[i + 1]
                && let Some(v) = self.outgoing[i].take()
            {
                self.retire(v);
            }
        }
    }
}

/// Returns true when the voice has faded out completely.
fn mix_voice(v: &mut Voice, out: &mut [f32], channels: usize, frames: usize, out_rate: u32, g0: f32, g1: f32) -> bool {
    let Some(track) = v.cue.track.as_ref() else { return true };
    let len = track.frames.len();
    if len < 2 {
        return true;
    }
    let step = f64::from(track.rate) / f64::from(out_rate);
    let inv = 1.0 / frames.max(1) as f32;
    for i in 0..frames {
        let idx = v.pos as usize;
        let frac = (v.pos - idx as f64) as f32;
        let (a, b) = (track.frames[idx], track.frames[(idx + 1) % len]);
        let s = |c: usize| {
            let (x, y) = (f32::from(a[c]), f32::from(b[c]));
            (x + (y - x) * frac) / 32768.0
        };
        let env = (v.x * std::f32::consts::FRAC_PI_2).sin();
        let g = env * (g0 + (g1 - g0) * i as f32 * inv);
        let (l, r) = (s(0) * g, s(1) * g);
        let frame = &mut out[i * channels..(i + 1) * channels];
        if channels == 1 {
            frame[0] += (l + r) * 0.5;
        } else {
            frame[0] += l;
            frame[1] += r;
        }
        v.x = (v.x + v.dx).clamp(0.0, 1.0);
        v.pos += step;
        if v.pos >= len as f64 {
            v.pos -= len as f64;
        }
    }
    v.dx < 0.0 && v.x <= 0.0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(rate: u32, secs: f32, amp: f32) -> Arc<MusicTrack> {
        let n = (rate as f32 * secs) as usize;
        let v = (amp * 32767.0) as i16;
        Arc::new(MusicTrack { rate, frames: vec![[v, v]; n] })
    }

    fn render(d: &mut MusicDeck, frames: usize) -> Vec<f32> {
        let mut out = vec![0.0; frames * 2];
        d.render_add(&mut out, 2);
        out
    }

    #[test]
    fn loops_without_end() {
        let (mut c, mut d) = deck(1000);
        c.set_volume(1.0);
        d.gain = 1.0;
        c.play(tone(1000, 0.1, 0.5), 0.0);
        let out = render(&mut d, 1000);
        assert!(out.iter().all(|s| (s - 0.5).abs() < 1e-3), "loops a 0.1 s track for 1 s");
    }

    #[test]
    fn crossfade_is_equal_power_and_frees_the_old_track() {
        let (mut c, mut d) = deck(1000);
        c.set_volume(1.0);
        d.gain = 1.0;
        let a = tone(1000, 1.0, 0.5);
        let weak = Arc::downgrade(&a);
        c.play(a, 0.0);
        render(&mut d, 10);
        c.play(tone(1000, 1.0, 0.25), 1.0);
        let out = render(&mut d, 1000);
        let mid = out[2 * 500];
        let expect = 0.5 * (std::f32::consts::FRAC_PI_4).cos() + 0.25 * (std::f32::consts::FRAC_PI_4).sin();
        assert!((mid - expect).abs() < 0.01, "{mid} vs {expect}");
        let tail = render(&mut d, 10);
        assert!((tail[0] - 0.25).abs() < 1e-3, "only the new track left: {}", tail[0]);
        c.collect();
        assert!(weak.upgrade().is_none(), "old track freed on the control side");
    }

    #[test]
    fn stop_fades_to_silence_and_volume_scales() {
        let (mut c, mut d) = deck(1000);
        c.set_volume(0.5);
        d.gain = 0.5;
        c.play(tone(1000, 1.0, 0.8), 0.0);
        let out = render(&mut d, 10);
        assert!((out[0] - 0.4).abs() < 1e-3);
        c.stop(0.1);
        render(&mut d, 200);
        assert!(!d.is_playing());
        assert!(render(&mut d, 10).iter().all(|&s| s == 0.0));
    }

    #[test]
    fn own_songs_shuffle_without_repeats_and_skip_broken_files() {
        let dir = std::env::temp_dir().join(format!("tmf-own-music-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for n in ["a.ogg", "b.OGG", "c.ogg", "note.txt"] {
            std::fs::write(dir.join(n), b"x").unwrap();
        }
        let mut own = OwnMusic::new(Some(dir.clone()));
        let mut before = None;
        for _ in 0..20 {
            let round: Vec<_> = (0..3).map(|_| own.next().unwrap()).collect();
            assert!(round.iter().all(|s| s.name() != "note.txt"));
            assert!(round[0] != round[1] && round[1] != round[2] && round[0] != round[2], "{round:?}");
            assert_ne!(before.as_ref(), Some(&round[0]), "no song twice in a row");
            before = Some(round[2].clone());
        }
        let (mut c, mut d) = deck(1000);
        let song = own.next().unwrap();
        c.current = Some(song.clone());
        c.generation.store(7, Ordering::Release);
        assert!(!own.advance(&song, &c));
        c.failed.store(7, Ordering::Release);
        assert!(own.advance(&song, &c), "a broken file is skipped");
        assert!((0..9).all(|_| own.next().unwrap() != song));
        assert!(!own.advance(&song, &c), "only the song handed out last");

        c.play(tone(1000, 10.0, 0.5), 0.0);
        c.current = own.next();
        let song = c.current.clone().unwrap();
        render(&mut d, 6900);
        assert!(!own.advance(&song, &c));
        render(&mut d, 200);
        assert!(own.advance(&song, &c), "three seconds before the end");
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(own.next().is_none());
    }

    #[test]
    fn resamples_by_rate() {
        let (mut c, mut d) = deck(48000);
        c.set_volume(1.0);
        d.gain = 1.0;
        let t = Arc::new(MusicTrack { rate: 24000, frames: (0..24000).map(|i| [i as i16, 0]).collect() });
        c.play(t, 0.0);
        let out = render(&mut d, 4);
        assert!((out[2 * 2] * 32768.0 - 1.0).abs() < 1e-2, "two output frames per source frame");
    }

    #[test]
    fn pick_is_stable_and_in_range() {
        let l: Vec<_> = (0..3).map(|i| MusicSource::Game(format!("{i}"))).collect();
        assert_eq!(pick(&l, 7), pick(&l, 7));
        assert!(pick(&[], 1).is_none());
        let hits: std::collections::HashSet<_> = (0..50).filter_map(|s| pick(&l, s)).collect();
        assert_eq!(hits.len(), 3);
    }

    #[test]
    #[ignore]
    fn music_of_the_install() {
        let set = PackSet::open(tmf_paths::find_packs(None).expect("Packs folder")).expect("packs");
        let menu = menu_music(&set).expect("menu music");
        let m = MusicTrack::load(&set, &menu).expect("decode menu music");
        assert!(m.duration_s() > 30.0, "{}", m.duration_s());
        for env in ["Stadium", "Speed", "Alpine", "Rally", "Bay", "Coast", "Island"] {
            let l = race_music(&set, env);
            assert!(!l.is_empty(), "{env}");
        }
        assert_eq!(race_music(&set, "Stadium").len(), 3);
        let heart = challenge_music(&set, "ChallengeMusics\\Trackmania Forever - HeartBeat.ogg", &[]).expect("HeartBeat");
        assert!(MusicTrack::load(&set, &heart).expect("decode").duration_s() > 30.0);

        // Offline: menu music, then a 1 s crossfade into the Stadium race music.
        let race = MusicTrack::load(&set, pick(&race_music(&set, "Stadium"), 0).unwrap()).expect("race");
        let (mut c, mut d) = deck(48000);
        c.set_volume(1.0);
        c.play(Arc::new(m), 0.0);
        let rms = |v: &[f32]| (v.iter().map(|s| s * s).sum::<f32>() / v.len() as f32).sqrt();
        let a = render(&mut d, 48000 * 5);
        c.play(Arc::new(race), 1.0);
        let b = render(&mut d, 48000 * 3);
        assert!(rms(&a[48000 * 2..]) > 0.01 && rms(&b[48000 * 4..]) > 0.01, "{} {}", rms(&a), rms(&b));
        assert!(b.iter().all(|s| s.abs() <= 2.0));
    }

    #[test]
    #[ignore]
    fn real_data_race_music_prefers_a_custom_ogg_and_skips_mux() {
        let set = PackSet::open(tmf_paths::find_packs(None).expect("Packs folder")).expect("packs");
        let own = pick_race_music(&set, "Stadium", Some("ChallengeMusics\\Trackmania Forever - HeartBeat.ogg"), &[], 7);
        assert_eq!(own.map(|s| s.name()), Some("Trackmania Forever - HeartBeat.ogg".to_string()));
        for custom in [Some("ChallengeMusics\\old.mux"), Some("ChallengeMusics\\missing.ogg"), None] {
            let s = pick_race_music(&set, "Stadium", custom, &[], 7).expect("environment track");
            assert!(s.name().contains("Stadium"), "{}", s.name());
        }
    }
}
