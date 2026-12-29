//! Ghosts from other replays for the MediaTracker (analysis of the original executable): the game
//! copies each ghost of the file into a ghost block of the clip, so the clip carries it whole. No track is compared.
//! For the view only a small path is kept, so that a thousand of them fit.

use std::path::Path;

use crate::file::{GhostRecord, ReplayFile, parse_ghost};
use crate::gbx::{FACADE, FormatError, IdReader, IdWriter, Reader, Result, Writer};
use crate::ghost::{GhostPose, dot4, lerp3, lerp4, normalize};

/// One recorded sample; velocity follows from the neighbours.
#[derive(Clone, Copy, Debug)]
struct Key {
    position: [f32; 3],
    rotation: [i16; 4],
    /// Bit i = wheel i has ground contact.
    contact: u8,
    /// The next sample lies elsewhere ([`crate::samples::torn`]).
    torn: bool,
}

/// The run of a ghost from its recorded samples.
#[derive(Clone, Debug, Default)]
pub struct RunPath {
    keys: Box<[Key]>,
    period_ms: u32,
}

impl RunPath {
    pub fn new(g: &GhostRecord) -> Result<RunPath> {
        let s = g.samples.as_ref().filter(|s| s.count() > 0 && s.period_ms > 0).ok_or_else(|| FormatError("ghost without samples".into()))?;
        let mut keys: Vec<Key> = Vec::with_capacity(s.count());
        let mut before = None;
        for i in 0..s.count() {
            let t = crate::samples::decode(s.sample(i))?;
            if let (Some(b), Some(k)) = (&before, keys.last_mut()) {
                k.torn = crate::samples::torn(b, &t, s.period_ms);
            }
            keys.push(Key {
                position: t.position,
                rotation: t.rotation().map(|v| (v * 32767.0).round() as i16),
                contact: (0..4).fold(0, |m, w| m | u8::from(t.vehicle.contact(w)) << w),
                torn: false,
            });
            before = Some(t);
        }
        Ok(RunPath { keys: keys.into(), period_ms: s.period_ms })
    }

    /// analysis of the original executable in seconds: the length of the ghost's block.
    pub fn duration(&self) -> f32 {
        self.keys.len() as f32 * self.period_ms as f32 / 1000.0
    }

    /// As [`crate::GhostTrack::pose_at`], but `None` once the run is over.
    pub fn pose_at(&self, race_time_ms: f64) -> Option<GhostPose> {
        let last = self.keys.len().checked_sub(1)?;
        if race_time_ms > f64::from(self.duration()) * 1000.0 {
            return None;
        }
        let lag = if race_time_ms > 0.0 { f64::from(crate::samples::SAMPLE_LAG_MS) } else { 0.0 };
        let t = ((race_time_ms + lag) / f64::from(self.period_ms)).clamp(0.0, last as f64);
        let i = t as usize;
        let f = (t - i as f64) as f32;
        let (a, b) = (&self.keys[i], &self.keys[(i + 1).min(last)]);
        let rotation = |k: &Key| normalize(k.rotation.map(|v| f32::from(v) / 32767.0));
        let (ra, mut rb) = (rotation(a), rotation(b));
        if dot4(ra, rb) < 0.0 {
            rb = rb.map(|v| -v);
        }
        let per_s = 1000.0 / self.period_ms as f32;
        let near = if f < 0.5 { a } else { b };
        let speed = |a: &Key, b: &Key| -> [f32; 3] { std::array::from_fn(|k| (b.position[k] - a.position[k]) * per_s) };
        let velocity = match a.torn {
            false => speed(a, b),
            // As on the way to it or away from it.
            true if f < 0.5 => self.keys[i.saturating_sub(1)..i].first().filter(|k| !k.torn).map_or([0.0; 3], |k| speed(k, a)),
            true => self.keys.get(i + 2).filter(|_| !b.torn).map_or([0.0; 3], |k| speed(b, k)),
        };
        let position = if a.torn { std::array::from_fn(|k| near.position[k] + velocity[k] * (f - f.round()) / per_s) } else { lerp3(a.position, b.position, f) };
        Some(GhostPose {
            race_time_ms,
            position,
            rotation: if a.torn { rotation(near) } else { normalize(lerp4(ra, rb, f)) },
            velocity,
            speed: velocity.iter().map(|v| v * v).sum::<f32>().sqrt(),
            wheel_contact: std::array::from_fn(|w| near.contact >> w & 1 != 0),
            ..Default::default()
        })
    }

    pub fn bytes(&self) -> usize {
        std::mem::size_of_val(&*self.keys)
    }
}

/// A ghost of the clip.
#[derive(Clone, Debug, Default)]
pub struct Imported {
    pub name: String,
    pub skin: String,
    /// Picture of the player, as the file names it.
    pub avatar: String,
    /// `None`: the run was not finished.
    pub race_time_ms: Option<u32>,
    pub path: RunPath,
    /// What a ghost block holds behind the class id, up to the end marker (`Block::Ghost::ghost_raw`).
    pub raw: Vec<u8>,
}

impl Imported {
    fn of(g: &GhostRecord, raw: Vec<u8>) -> Result<Imported> {
        Ok(Imported { name: g.nickname.clone(), skin: g.skins.first().cloned().unwrap_or_default(), avatar: g.avatar.clone(), race_time_ms: g.race_time_ms, path: RunPath::new(g)?, raw })
    }

    /// Ghost `n` of a replay that stays in it (no raw data).
    pub fn in_replay(file: &ReplayFile, n: usize) -> Result<Imported> {
        Self::of(file.ghost_at(n).ok_or_else(|| FormatError(format!("replay has no ghost {n}")))?, Vec::new())
    }

    /// All ghosts of a replay, ready for ghost blocks.
    pub fn from_replay(file: &ReplayFile) -> Result<Vec<Imported>> {
        file.ghosts()
            .map(|g| {
                let mut w = Writer::new();
                // Only new definitions, like the rest of a clip (`tmf_gbx::mediatracker_write`).
                crate::extract::encode_ghost(g, &mut w, &mut IdWriter::definitions_only())?;
                w.u32(FACADE);
                let mut one = Self::of(g, w.out)?;
                one.raw.shrink_to_fit();
                if one.name.is_empty() {
                    one.name = file.info.as_ref().map(|i| i.nickname.clone()).unwrap_or_default();
                }
                Ok(one)
            })
            .collect()
    }

    pub fn read(path: &Path) -> Result<Vec<Imported>> {
        Self::from_replay(&ReplayFile::read_path(path)?)
    }

    /// From the data of a ghost block. Names defined earlier in the file stay empty.
    pub fn from_block(raw: Vec<u8>) -> Result<Imported> {
        let g = parse_ghost(&mut Reader::new(&raw), &mut IdReader::inside())?;
        Self::of(&g, raw)
    }

    /// Memory of the run: the path and the data for saving.
    pub fn bytes(&self) -> usize {
        std::mem::size_of::<Imported>() + self.path.bytes() + self.raw.capacity() + self.name.capacity() + self.skin.capacity() + self.avatar.capacity()
    }
}

/// Reads many replays side by side; the order stays. Files that cannot be read are left out and counted.
pub fn read_all(files: &[std::path::PathBuf], done: &std::sync::atomic::AtomicUsize) -> (Vec<Imported>, usize) {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let next = AtomicUsize::new(0);
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get() / 2).clamp(1, 8);
    let mut all: Vec<(usize, Result<Vec<Imported>>)> = std::thread::scope(|s| {
        let work = || {
            let mut out = Vec::new();
            loop {
                let i = next.fetch_add(1, Ordering::Relaxed);
                let Some(p) = files.get(i) else { break };
                out.push((i, Imported::read(p)));
                done.fetch_add(1, Ordering::Relaxed);
            }
            out
        };
        let threads: Vec<_> = (0..threads).map(|_| s.spawn(work)).collect();
        threads.into_iter().flat_map(|t| t.join().unwrap_or_default()).collect()
    });
    all.sort_by_key(|x| x.0);
    let (mut good, mut bad) = (Vec::with_capacity(all.len()), 0);
    for (i, r) in all {
        match r {
            Ok(mut g) => good.append(&mut g),
            Err(e) => {
                eprintln!("attempt {} not read: {e}", i + 1);
                bad += 1;
            }
        }
    }
    (good, bad)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn behind_a_portal_the_car_does_not_fly_across_the_track() {
        let key = |x: f32, torn| Key { position: [x, 0.0, 0.0], rotation: [0, 0, 0, 32767], contact: 0, torn };
        let run = |torn| RunPath { keys: [key(0.0, false), key(5.0, torn), key(505.0, false), key(510.0, false)].into(), period_ms: 100 };
        // The samples are 10 ms behind.
        let x = |r: &RunPath, ms: f64| r.pose_at(ms - 10.0).unwrap().position[0];
        for (ms, there) in [(50.0, 2.5), (100.0, 5.0), (140.0, 7.0), (160.0, 503.0), (200.0, 505.0), (250.0, 507.5)] {
            assert!((x(&run(true), ms) - there).abs() < 0.01, "{ms}: {}", x(&run(true), ms));
        }
        assert!((x(&run(false), 150.0) - 255.0).abs() < 0.1, "after a respawn as in the game");
    }
}
