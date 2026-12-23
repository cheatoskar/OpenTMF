//! Best time and ghost on 3D tracks driven alone. A run there has no challenge and no replay the game could read, so it is
//! kept apart from records, medals and replays: one small file per track beside the profile's records, which none of them
//! ever reads. The own ghost is shown like that of an ordinary track.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use tmf_mp::crypto::sha256;
use tmf_scene::*;
use tmf_track3d::{Settings, Track};

use crate::ghost::Ghost;
use crate::net_sim::{lock, pass_on};
use crate::{experiment, track3d};

const MAGIC: &[u8; 9] = b"OTM3DRUN\x01";
const PERIOD_MS: u32 = 50;
/// A longer run keeps its time but has no ghost.
const MAX_SAMPLES: usize = 100_000;
const MAX_SPLITS: usize = 10_000;
const MAX_FILE: u64 = 4 << 20;

/// Position and rotation.
type Sample = ([f32; 3], [f32; 4]);

#[derive(Clone, Debug, Default, PartialEq)]
struct Run {
    finish_ms: u32,
    /// Checkpoints, lap lines and the finish.
    splits: Vec<u32>,
    /// At the start, then every [`PERIOD_MS`], and at the finish.
    samples: Vec<Sample>,
}

impl Run {
    fn to_bytes(&self) -> Vec<u8> {
        let mut out = MAGIC.to_vec();
        out.extend(self.finish_ms.to_le_bytes());
        out.extend((self.splits.len() as u32).to_le_bytes());
        out.extend(self.splits.iter().flat_map(|s| s.to_le_bytes()));
        out.extend((self.samples.len() as u32).to_le_bytes());
        out.extend(self.samples.iter().flat_map(|(p, r)| p.iter().chain(r)).flat_map(|v| v.to_le_bytes()));
        out
    }

    fn from_bytes(data: &[u8]) -> Option<Run> {
        let mut words = data.strip_prefix(MAGIC)?.chunks(4).map(|c| c.try_into().ok().map(u32::from_le_bytes));
        let mut next = || words.next().flatten();
        let finish_ms = next()?;
        let splits: Vec<u32> = (0..Some(next()? as usize).filter(|n| *n <= MAX_SPLITS)?).map(|_| next()).collect::<Option<_>>()?;
        let n = Some(next()? as usize).filter(|n| *n <= MAX_SAMPLES)?;
        let mut number = || next().map(f32::from_bits).filter(|v| v.is_finite());
        let mut samples = Vec::new();
        for _ in 0..n {
            samples.push(([number()?, number()?, number()?], [number()?, number()?, number()?, number()?]));
        }
        (words.next().is_none() && finish_ms > 0).then_some(Run { finish_ms, splits, samples })
    }

    #[cfg(feature = "fv")]
    fn ghost(&self) -> Option<Ghost> {
        use tmf_replay::{GhostSource, GhostTick, GhostTrack};
        if self.samples.is_empty() {
            return None;
        }
        Some(Ghost::of_own_run(GhostTrack {
            source: GhostSource::RecordedSamples,
            period_ms: PERIOD_MS,
            lag_ms: 0,
            ticks: self.samples.iter().map(|(p, r)| GhostTick::new(*p, *r, [0.0; 3])).collect(),
            checkpoint_ms: self.splits.clone(),
            finish_ms: Some(self.finish_ms),
            checkpoints_total: self.splits.len() as u32,
            map_uid: String::new(),
            player: String::new(),
            avatar: String::new(),
        }))
    }

    #[cfg(not(feature = "fv"))]
    fn ghost(&self) -> Option<Ghost> {
        None
    }
}

#[derive(Debug, Default)]
struct Tape {
    run: Run,
    seen: (u32, u32),
    /// The finish is in it, or the run is too long for a ghost.
    closed: bool,
    /// Finished and not looked at yet; stays over a restart.
    done: Option<Run>,
}

impl Tape {
    fn note(&mut self, s: &SimSnapshot) {
        if self.run.finish_ms > 0 {
            return;
        }
        let time = u32::try_from(s.race_time_ms).unwrap_or(u32::MAX);
        let sample = (s.car.position, s.car.rotation);
        if time == 0 && !self.closed {
            // The car settles until the start signal.
            self.run.samples = vec![sample];
        } else if time >= self.run.samples.len() as u32 * PERIOD_MS && !self.closed {
            self.run.samples.push(sample);
        }
        if self.run.samples.len() >= MAX_SAMPLES {
            (self.run.samples, self.closed) = (Vec::new(), true);
        }
        let now = (s.checkpoints_collected, s.laps_completed);
        let was = std::mem::replace(&mut self.seen, now);
        let passed = now.0.saturating_sub(was.0) + now.1.saturating_sub(was.1);
        for _ in 0..passed.min(MAX_SPLITS as u32) {
            if self.run.splits.len() < MAX_SPLITS {
                self.run.splits.push(time);
            }
        }
        if let Some(finish) = s.finish_time_ms.filter(|_| s.race_completed) {
            self.run.finish_ms = finish;
            if !self.closed {
                self.run.samples.push(sample);
            }
            self.done = Some(self.run.clone()).filter(|r| self.done.as_ref().is_none_or(|d| r.finish_ms < d.finish_ms)).or(self.done.take());
        }
    }

    fn restart(&mut self, s: &SimSnapshot) {
        *self = Tape { seen: (s.checkpoints_collected, s.laps_completed), done: self.done.take(), ..Tape::default() };
        self.note(s);
    }
}

struct TapeSim {
    inner: Box<dyn Simulation>,
    tape: Arc<Mutex<Tape>>,
}

impl Simulation for TapeSim {
    fn step(&mut self, ticks: u32) -> SimResult<SimSnapshot> {
        let mut last = None;
        for _ in 0..ticks {
            let s = self.inner.step(1)?;
            lock(&self.tape).note(&s);
            last = Some(s);
        }
        last.map_or_else(|| self.inner.snapshot(), Ok)
    }
    fn push_input(&mut self, input: Input) -> SimResult<()> {
        self.inner.push_input(input)
    }
    fn restart(&mut self) -> SimResult<SimSnapshot> {
        let s = self.inner.restart()?;
        lock(&self.tape).restart(&s);
        Ok(s)
    }
    fn set_motion(&mut self, motion: &CarMotion) -> SimResult<()> {
        self.inner.set_motion(motion)
    }
    pass_on!();
}

/// The render thread's side.
pub struct Keeper {
    tape: Arc<Mutex<Tape>>,
    /// `None`: nothing is written (automated runs).
    file: Option<PathBuf>,
    best: Option<Run>,
    /// The ghost on the track is not the best run any more.
    renewed: bool,
}

/// `alone`: driven live by the only player here. `dir`: folder of the profile's records.
pub fn watch(sim: Box<dyn Simulation>, alone: bool, dir: Option<&Path>) -> (Box<dyn Simulation>, Option<Keeper>) {
    let Some(track) = track3d::saved().filter(|_| alone && sim.mode() == Mode::Live) else { return (sim, None) };
    let portals = experiment::on("portal");
    let file = dir.map(|d| d.join("3d").join(format!("{}.run", key(&track, portals))));
    let best = file.as_deref().and_then(read);
    if let Some(b) = &best {
        println!("3D track: own best time {}", tmf_ui::format_time(b.finish_ms));
    }
    let tape = Arc::new(Mutex::new(Tape::default()));
    if let Ok(s) = sim.snapshot() {
        lock(&tape).restart(&s);
    }
    (Box::new(TapeSim { inner: sim, tape: tape.clone() }), Some(Keeper { tape, file, best, renewed: false }))
}

/// Everything a time depends on: faces, laps, gates and modes, not the name.
fn key(track: &Track, portals: bool) -> String {
    let rules = Settings { name: String::new(), credit: None, ..track.settings.clone() }.to_string();
    let c = &track.collision;
    let mut all = (rules.len() as u64).to_le_bytes().to_vec();
    all.extend(rules.as_bytes());
    all.extend(c.positions.iter().flatten().flat_map(|v| v.to_le_bytes()));
    all.extend(c.triangles.iter().flatten().flat_map(|v| v.to_le_bytes()));
    all.extend(&c.surfaces);
    all.push(u8::from(portals));
    sha256(&all)[..16].iter().map(|b| format!("{b:02x}")).collect()
}

fn read(file: &Path) -> Option<Run> {
    if std::fs::metadata(file).ok()?.len() > MAX_FILE {
        return None;
    }
    let run = Run::from_bytes(&std::fs::read(file).ok()?);
    if run.is_none() {
        eprintln!("3D track: the file of the best time is damaged and will be replaced");
    }
    run
}

/// Next to the target first, so that a crash never leaves half a file.
fn write(file: &Path, run: &Run) -> std::io::Result<()> {
    if let Some(d) = file.parent() {
        std::fs::create_dir_all(d)?;
    }
    let new = file.with_extension("run.tmp");
    std::fs::write(&new, run.to_bytes())?;
    std::fs::rename(&new, file)
}

impl Keeper {
    pub fn best_ms(&self) -> Option<u32> {
        self.best.as_ref().map(|b| b.finish_ms)
    }

    pub fn ghost(&self) -> Option<Ghost> {
        self.best.as_ref().and_then(Run::ghost)
    }

    /// Takes a run that has finished.
    pub fn poll(&mut self) {
        let Some(run) = lock(&self.tape).done.take() else { return };
        if self.best_ms().is_some_and(|b| b <= run.finish_ms) {
            return;
        }
        println!("3D track: new best time {}", tmf_ui::format_time(run.finish_ms));
        if let Some(Err(e)) = self.file.as_deref().map(|f| write(f, &run)) {
            eprintln!("3D track: best time not saved: {e}");
        }
        (self.best, self.renewed) = (Some(run), true);
    }

    /// Once after a new best time: the ghost for the next attempt.
    pub fn renewed(&mut self) -> bool {
        std::mem::take(&mut self.renewed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(time: u64, checkpoints: u32, laps: u32, finish: Option<u32>) -> SimSnapshot {
        let car = CarState { position: [time as f32, 0.0, 0.0], ..Default::default() };
        SimSnapshot { tick: time / 10, race_time_ms: time, car, checkpoints_collected: checkpoints, laps_completed: laps, finish_time_ms: finish, race_completed: finish.is_some(), ..Default::default() }
    }

    fn drive(t: &mut Tape, finish: u64) {
        t.restart(&at(0, 0, 0, None));
        for time in (10..=finish + 300).step_by(10) {
            let end = (time >= finish).then_some(finish as u32);
            t.note(&at(time, u32::from(time >= 100), u32::from(time >= 200) + u32::from(end.is_some()), end));
        }
    }

    #[test]
    fn a_run_has_its_splits_and_reaches_the_finish() {
        let mut t = Tape::default();
        drive(&mut t, 330);
        let run = t.done.clone().unwrap();
        assert_eq!((run.finish_ms, run.splits.as_slice()), (330, &[100, 200, 330][..]));
        assert_eq!(run.samples.iter().map(|s| s.0[0]).collect::<Vec<_>>(), [0.0, 50.0, 100.0, 150.0, 200.0, 250.0, 300.0, 330.0]);
        // The better of two nobody has looked at yet.
        drive(&mut t, 400);
        assert_eq!(t.done.as_ref().unwrap().finish_ms, 330);
        drive(&mut t, 310);
        assert_eq!(t.done.as_ref().unwrap().finish_ms, 310);
        t.restart(&at(0, 0, 0, None));
        assert!(t.done.is_some() && t.run.splits.is_empty(), "a restart keeps it");
    }

    #[test]
    fn a_file_comes_back_and_a_damaged_one_does_not() {
        let mut t = Tape::default();
        drive(&mut t, 330);
        let run = t.done.unwrap();
        let bytes = run.to_bytes();
        assert_eq!(Run::from_bytes(&bytes), Some(run));
        assert!((0..bytes.len()).all(|i| Run::from_bytes(&bytes[..i]).is_none()));
        let mut long = bytes.clone();
        long.extend([0; 4]);
        assert!(Run::from_bytes(&long).is_none());
        let mut many = bytes;
        many[MAGIC.len() + 4..][..4].fill(0xff);
        assert!(Run::from_bytes(&many).is_none());
    }

    #[test]
    fn only_a_better_time_replaces_the_best() {
        let dir = std::env::temp_dir().join(format!("opentmf-kart-{}", std::process::id()));
        let file = dir.join("3d").join("x.run");
        let mut k = Keeper { tape: Arc::default(), file: Some(file.clone()), best: None, renewed: false };
        for (time, best, renewed) in [(400, 400, true), (500, 400, false), (330, 330, true)] {
            drive(&mut lock(&k.tape), time);
            k.poll();
            assert_eq!((k.best_ms(), k.renewed(), k.renewed()), (Some(best), renewed, false));
        }
        assert_eq!(read(&file).unwrap().finish_ms, 330);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_key_knows_the_laps_and_not_the_name() {
        let one = Track::circuit(Some(1)).unwrap();
        let (model, mut s) = tmf_track3d::circuit::build();
        (s.name, s.laps) = ("Other name".into(), 1);
        let renamed = Track::build(&model, s).unwrap();
        assert_eq!(key(&one, false), key(&renamed, false));
        assert_ne!(key(&one, false), key(&Track::circuit(Some(2)).unwrap(), false));
        assert_ne!(key(&one, false), key(&one, true));
    }
}
