//! Checking a finish by driving its inputs again. Needs the physics and the game data, so it is optional: the server
//! takes any [`Verifier`], without one it only checks times against its clock.

use crate::inputs::InputLog;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, SyncSender, channel, sync_channel};
use tmf_scene::{SimResult, Simulation};

#[derive(Clone, Debug)]
pub struct Job {
    pub ticket: u64,
    pub track: PathBuf,
    pub time_ms: u32,
    pub inputs: InputLog,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    Right,
    Wrong,
    /// The simulation could not be run: no statement about the player.
    Unknown,
}

pub trait Verifier: Send {
    /// `false`: too much to do, the job is not taken.
    fn submit(&mut self, job: Job) -> bool;
    fn poll(&mut self) -> Option<(u64, Verdict)>;
}

/// Jobs waiting at most: one finish of every player.
const QUEUE: usize = crate::MAX_PLAYERS;

/// One thread that keeps the simulation of the current track.
pub struct SimVerifier {
    jobs: SyncSender<Job>,
    done: Receiver<(u64, Verdict)>,
}

impl SimVerifier {
    /// `open`: a live simulation of a track file.
    pub fn new(open: impl FnMut(&Path) -> SimResult<Box<dyn Simulation>> + Send + 'static) -> std::io::Result<SimVerifier> {
        let (jobs, todo) = sync_channel(QUEUE);
        let (out, done) = channel();
        std::thread::Builder::new().name("verify".into()).spawn(move || work(open, &todo, &out))?;
        Ok(SimVerifier { jobs, done })
    }
}

fn work(mut open: impl FnMut(&Path) -> SimResult<Box<dyn Simulation>>, todo: &Receiver<Job>, out: &Sender<(u64, Verdict)>) {
    let mut current: Option<(PathBuf, Box<dyn Simulation>)> = None;
    while let Ok(job) = todo.recv() {
        if current.as_ref().is_none_or(|(p, _)| *p != job.track) {
            // The old one goes first: two loaded tracks at once would double the memory.
            drop(current.take());
            current = open(&job.track).inspect_err(|e| eprintln!("Track for checking times not loaded: {e}")).ok().map(|s| (job.track.clone(), s));
        }
        let verdict = match current.as_mut().map(|(_, sim)| job.inputs.drive(sim.as_mut(), job.time_ms.saturating_add(100))) {
            Some(Ok(time)) if time == Some(job.time_ms) => Verdict::Right,
            Some(Ok(_)) => Verdict::Wrong,
            Some(Err(_)) | None => Verdict::Unknown,
        };
        if out.send((job.ticket, verdict)).is_err() {
            return;
        }
    }
}

impl Verifier for SimVerifier {
    fn submit(&mut self, job: Job) -> bool {
        self.jobs.try_send(job).is_ok()
    }

    fn poll(&mut self) -> Option<(u64, Verdict)> {
        self.done.try_recv().ok()
    }
}

/// A straight of 100 m: throttle adds speed, nothing else happens.
#[cfg(test)]
pub(crate) mod fake {
    use tmf_scene::*;

    #[derive(Default)]
    pub struct Straight {
        tick: u64,
        x: f32,
        v: f32,
        gas: bool,
        finish: Option<u32>,
    }

    impl Simulation for Straight {
        fn render_scene(&self) -> SimResult<RenderScene> {
            Ok(RenderScene::default())
        }
        fn mode(&self) -> Mode {
            Mode::Live
        }
        fn step(&mut self, ticks: u32) -> SimResult<SimSnapshot> {
            for _ in 0..ticks {
                self.tick += 1;
                self.v += if self.gas { 0.1 } else { 0.0 };
                self.x += self.v * 0.01;
                if self.x >= 100.0 && self.finish.is_none() {
                    self.finish = Some(self.tick as u32 * TICK_MS);
                }
            }
            self.snapshot()
        }
        fn snapshot(&self) -> SimResult<SimSnapshot> {
            let car = CarState { position: [self.x, 0.0, 0.0], rotation: [0.0, 0.0, 0.0, 1.0], linear_velocity: [self.v, 0.0, 0.0], ..Default::default() };
            Ok(SimSnapshot { tick: self.tick, race_time_ms: self.tick * u64::from(TICK_MS), car, finish_time_ms: self.finish, race_completed: self.finish.is_some(), ..Default::default() })
        }
        fn push_input(&mut self, input: Input) -> SimResult<()> {
            if let Input::Switch { action: InputAction::Accelerate, pressed } = input {
                self.gas = pressed;
            }
            Ok(())
        }
        fn restart(&mut self) -> SimResult<SimSnapshot> {
            *self = Straight::default();
            self.snapshot()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::fake::Straight;
    use super::*;
    use tmf_scene::{Input, InputAction, SimError};

    #[test]
    fn only_the_time_that_was_driven_is_right() {
        let mut inputs = InputLog::default();
        inputs.push(20, Input::Switch { action: InputAction::Accelerate, pressed: true });
        let time = inputs.drive(&mut Straight::default(), 60_000).unwrap().unwrap();
        let mut v = SimVerifier::new(|p| {
            if p == Path::new("missing") { Err(SimError("no file".into())) } else { Ok(Box::<Straight>::default()) }
        })
        .unwrap();
        let job = |ticket, track: &str, time_ms, inputs: &InputLog| Job { ticket, track: track.into(), time_ms, inputs: inputs.clone() };
        assert!(v.submit(job(1, "a", time, &inputs)));
        assert!(v.submit(job(2, "a", time - 10, &inputs)));
        assert!(v.submit(job(3, "a", time, &InputLog::default())));
        assert!(v.submit(job(4, "missing", time, &inputs)));
        assert!(v.submit(job(5, "a", time, &inputs)));
        let got: Vec<_> = (0..5).map(|_| v.done.recv().unwrap()).collect();
        assert_eq!(got, [(1, Verdict::Right), (2, Verdict::Wrong), (3, Verdict::Wrong), (4, Verdict::Unknown), (5, Verdict::Right)]);
    }
}
